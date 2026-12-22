#![allow(dead_code)]

use base::ItemId;
use limits::CompilationConfig;
use mir::{
    BodyBuf, Declaration, Entry, Function, Generics, IntTy, List, Operand, PackedDeclaration,
    PackedFunction, Repr, TermBuf, Ty, TypeDefinition, VariantBuf,
};
use rattle_wasm::compiler::{Compiler, Options};
use rattle_wasm::program::Program;
use std::path::PathBuf;
use std::process::Command;

pub const U8: Ty = Ty::Int(IntTy::U8);
pub const I8: Ty = Ty::Int(IntTy::I8);
pub const U16: Ty = Ty::Int(IntTy::U16);
pub const I16: Ty = Ty::Int(IntTy::I16);
pub const U32: Ty = Ty::Int(IntTy::U32);
pub const I32: Ty = Ty::Int(IntTy::I32);
pub const U64: Ty = Ty::Int(IntTy::U64);
pub const I64: Ty = Ty::Int(IntTy::I64);
pub const U128: Ty = Ty::Int(IntTy::U128);
pub const I128: Ty = Ty::Int(IntTy::I128);

pub fn c(ty: Ty, bits: u64) -> Operand {
    Operand::Constant(ty, bits)
}

pub fn l(local: u32) -> Operand {
    Operand::Copy(local)
}

pub struct Fun {
    pub generics: u32,
    pub terms: TermBuf,
    pub params: Vec<Ty>,
    pub result: Ty,
    pub vars: Vec<Ty>,
    pub body: BodyBuf,
}

impl Fun {
    pub fn new(params: &[Ty], result: Ty, vars: &[Ty]) -> Fun {
        Fun {
            generics: 0,
            terms: TermBuf::new(),
            params: params.to_vec(),
            result,
            vars: vars.to_vec(),
            body: BodyBuf::new(),
        }
    }
}

pub struct Outcome {
    pub status: i32,
    pub stdout: String,
    pub stderr: String,
    pub report: String,
}

pub struct Case {
    pub program: Program,
    pub root: ItemId,
    pub most_pages: Option<u32>,
    name: String,
}

impl Case {
    pub fn new(name: &str) -> Case {
        Case {
            program: Program::new(CompilationConfig::new(128)),
            root: ItemId::root("test"),
            most_pages: None,
            name: String::from(name),
        }
    }

    pub fn id(&self, name: &str) -> ItemId {
        self.root.child(name)
    }

    pub fn add(&mut self, name: &str, fun: Fun) -> ItemId {
        self.add_entered(name, fun, Entry::Start)
    }

    pub fn add_entered(&mut self, name: &str, fun: Fun, entry: Entry<'_>) -> ItemId {
        let id = self.id(name);
        let function = Function {
            generics: Generics {
                parameter_count: fun.generics,
                terms: fun.terms.as_list(),
            },
            parameters: List::new(&fun.params),
            result: fun.result,
            variables: List::new(&fun.vars),
            entry,
            body: fun.body.as_body(),
        };
        self.program
            .add_function(id, name, PackedFunction::new(&function));
        id
    }

    pub fn declare(&mut self, name: &str, declaration: &Declaration<'_>) -> ItemId {
        let id = self.id(name);
        self.program
            .add_declaration(id, name, PackedDeclaration::new(declaration));
        id
    }

    pub fn structure(&mut self, name: &str, fields: &[Ty]) -> ItemId {
        self.enumeration(name, &[fields])
    }

    pub fn enumeration(&mut self, name: &str, variants: &[&[Ty]]) -> ItemId {
        let mut buffer = VariantBuf::new();
        for fields in variants {
            buffer.push(&List::new(fields));
        }
        let definition = TypeDefinition {
            generics: Generics {
                parameter_count: 0,
                terms: List::empty(),
            },
            variants: buffer.as_list(),
            repr: Repr::default(),
            hides_niche: false,
        };
        self.declare(name, &Declaration::Type(definition))
    }

    pub fn run(&self) -> Outcome {
        self.run_with("")
    }

    pub fn run_with(&self, input: &str) -> Outcome {
        self.run_as(input, &[], &[])
    }

    pub fn run_as(&self, input: &str, arguments: &[&str], variables: &[(&str, &str)]) -> Outcome {
        let mut compiler = Compiler::new(&self.program, Options::new());
        let output = match compiler.build(self.id("main")) {
            Ok(output) => output,
            Err(reason) => panic!("{}: did not compile: {}", self.name, reason),
        };
        let report = rattle_wasm::report::summary(&compiler, &output);
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let directory = root.join("target").join("cases");
        std::fs::create_dir_all(&directory).unwrap();
        let path = directory.join(format!("{}.wasm", self.name));
        std::fs::write(&path, &output.wasm).unwrap();

        let checked = Command::new("wasm-tools")
            .arg("validate")
            .arg(&path)
            .output()
            .expect("wasm-tools is needed to check the modules");
        if !checked.status.success() {
            panic!(
                "{}: the module is not valid: {}\n{}",
                self.name,
                String::from_utf8_lossy(&checked.stderr),
                report
            );
        }

        let input_path = directory.join(format!("{}.in", self.name));
        std::fs::write(&input_path, input).unwrap();
        let mut node = Command::new("node");
        if let Some(pages) = self.most_pages {
            node.arg(format!("--wasm-max-mem-pages={pages}"));
        }
        let ran = node
            .arg(root.join("host").join("node.mjs"))
            .arg(&path)
            .args(arguments)
            .envs(variables.iter().copied())
            .stdin(std::fs::File::open(&input_path).unwrap())
            .output()
            .expect("node is needed to run the modules");
        Outcome {
            status: ran.status.code().unwrap_or(-1),
            stdout: String::from_utf8_lossy(&ran.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&ran.stderr).into_owned(),
            report,
        }
    }

    pub fn status(&self) -> i32 {
        let outcome = self.run();
        if outcome.status >= 132 {
            eprintln!("{}\n{}", outcome.stderr, outcome.report);
        }
        outcome.status
    }
}
