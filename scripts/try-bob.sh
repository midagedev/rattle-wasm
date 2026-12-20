#!/bin/bash
set -euo pipefail

usage='usage: scripts/try-bob.sh WORK_DIR'
work=${1:?$usage}
here=$(cd "$(dirname "$0")/.." && pwd)

source "$here/scripts/pins.sh"
bob_url=https://github.com/Bndrwe/bob.git
bob_commit=38c5000dbf6ed1eefd38a730b6f7eb4f13010538
bob_sha256=9eb178a38ede664475ca8f418aff7edff4cf656fd2012c720fd19670e1b212fb

mkdir -p "$work"
cd "$work"
work=$PWD

fetch() {
  [ -f "$2" ] && echo "$3  $2" | sha256sum --check --status || curl -sSL --fail -o "$2" "$1"
  echo "$3  $2" | sha256sum --check --status || { echo "$2 has another sha256 than $3" >&2; exit 1; }
}

checkout() {
  [ -d "$1/.git" ] || { git init -q "$1" && git -C "$1" remote add origin "$2"; }
  [ "$(git -C "$1" rev-parse -q --verify HEAD 2> /dev/null || true)" = "$3" ] && return
  [ $# -lt 4 ] || git -C "$1" sparse-checkout set --no-cone "${@:4}"
  git -C "$1" fetch -q --depth 1 --filter=blob:none origin "$3"
  git -C "$1" checkout -q FETCH_HEAD
}

millis() {
  echo $(( ($(date +%s%N) - $1) / 1000000 ))
}

echo "::group::toolchain"
if [ ! -x release/bin/rattle ]; then
  fetch "$release_url" release.tar.zst "$release_sha256"
  mkdir -p release
  zstd -dc release.tar.zst | tar xf - -C release --strip-components 1 --wildcards \
    '*/bin/rattle' '*/lib' '*/toolchain/root/bazel-out/k8-fastbuild/bin/library/*/*.rt[ico]'
fi
echo "$compiler_sha256  release/bin/rattle" | sha256sum --check --status ||
  { echo "release/bin/rattle has another sha256 than $compiler_sha256" >&2; exit 1; }

if [ ! -x binaryen/bin/wasm-opt ]; then
  fetch "$binaryen_url" binaryen.tar.gz "$binaryen_sha256"
  mkdir -p binaryen
  tar xzf binaryen.tar.gz -C binaryen --strip-components 1
fi

checkout upstream "$upstream_url" "$upstream_commit" /rattle/library /rattle/compiler/limits /rattle/compiler/base \
  /rattle/compiler/encoding /rattle/compiler/mir /rattle/compiler/backend/abi/layout /rattle/compiler/cli/header \
  /rattle/compiler/lemmas /rattle/third_party
checkout bob "$bob_url" "$bob_commit" /src /kernel /dist /bench/tasks /bench/cases /examples

export TREE=upstream/rattle STAGE=stage RATTLE=release/bin/rattle
"$here/scripts/stage.sh" release stage > /dev/null
"$here/scripts/build-with-rattle.sh" tool > /dev/null
"$here/scripts/mir.sh" mir library > /dev/null
grep -c . /proc/cpuinfo | sed 's/^/lines of cpuinfo: /'
nproc | sed 's/^/processors: /'
node --version
echo "::endgroup::"

echo "::group::MIR of bob's crates"
started=$(date +%s%N)
"$here/scripts/mir.sh" mir kernel bob/kernel/src/lib.rt
echo "kernel: $(millis "$started") ms"
started=$(date +%s%N)
"$here/scripts/mir.sh" mir bob bob/src/main.rt kernel
echo "bob: $(millis "$started") ms"
wc -c mir/kernel.rtm mir/bob.rtm
echo "::endgroup::"

echo "::group::rattle-wasm on the MIR"
started=$(date +%s%N)
status=0
tool/rattle-wasm --crate-name bob --output bob.plain.wasm \
  mir/{core,os,access,global,alloc,heap,std,kernel,bob}.rtm 2> report.txt || status=$?
echo "rattle-wasm: status $status, $(millis "$started") ms"
head -c 20000 report.txt
[ "$status" = 0 ] || exit 1
started=$(date +%s%N)
PATH=$PWD/binaryen/bin:$PATH "$here/scripts/optimize.sh" bob.plain.wasm bob.wasm $wasm_opt_options
echo "wasm-opt: $(millis "$started") ms"
wc -c bob.plain.wasm bob.wasm
gzip -9 -c bob.wasm | wc -c | sed 's/^/bob.wasm after gzip: /'
echo "::endgroup::"

native=$work/bob/dist/bob-linux-x86_64
echo "$bob_sha256  $native" | sha256sum --check --status ||
  { echo "$native has another sha256 than $bob_sha256" >&2; exit 1; }
chmod +x "$native"

failed=0
cases=0
agreed=0
given=()
module=$work/bob.wasm
host=$here/host

want() {
  [ -z "${ONLY:-}" ] || [[ " $ONLY " == *" $1 "* ]]
}

plain() {
  sed -E 's/[0-9]+(\.[0-9]+)?ms/Nms/g; s/"elapsed_ms":[0-9.e+-]+/"elapsed_ms":N/g'
}

listing() {
  (cd "$1" && find . -type f | sed 's|^\./||' | LC_ALL=C sort | while read -r file; do
    printf '%s\t%s\t%s\n' "$file" "$(wc -c < "$file" | tr -d ' ')" "$(sha256sum "$file" | cut -c -64)"
  done)
}

run_case() {
  local name=$1 input=$2
  shift 2
  local folder=$work/runs/$name options=() file here_status there_status started here_time there_time verdict=same inner
  input=$(realpath "$input")
  rm -rf "$folder"
  mkdir -p "$folder/native"
  for file in "${given[@]}"; do
    cp "$file" "$folder/native/"
    options+=(--file "$(basename "$file")=$file")
  done
  started=$(date +%s%N)
  here_status=0
  (cd "$folder/native" && timeout 900 "$native" "$@" < "$input" > ../native.out 2> ../native.err) || here_status=$?
  here_time=$(millis "$started")
  listing "$folder/native" > "$folder/native.list"
  started=$(date +%s%N)
  there_status=0
  timeout 900 node "$host/node.mjs" --files "$folder/wasm.list" "${options[@]}" "$module" "$@" \
    < "$input" > "$folder/wasm.out" 2> "$folder/wasm.err" || there_status=$?
  there_time=$(millis "$started")
  touch "$folder/wasm.list"
  [ "$here_status" = "$there_status" ] || verdict=differs
  cmp -s <(plain < "$folder/native.out") <(plain < "$folder/wasm.out") || verdict=differs
  cmp -s <(plain < "$folder/native.err") <(plain < "$folder/wasm.err") || verdict=differs
  cmp -s "$folder/native.list" "$folder/wasm.list" || verdict=differs
  inner=$(grep -ohE '"elapsed_ms":[0-9.]+|trace=[0-9.]+ms' "$folder/native.out" "$folder/wasm.out" | tr '\n' ' ' || true)
  echo "$name: $verdict; native status $here_status in $here_time ms, wasm status $there_status in $there_time ms; $inner"
  cases=$((cases + 1))
  [ "$verdict" != same ] || agreed=$((agreed + 1))
  if [ "$verdict" != same ] || [ "${SHOW:-}" ]; then
    [ "$verdict" = same ] || failed=1
    echo "--- native stdout"; head -c 3000 "$folder/native.out"
    echo "--- wasm stdout"; head -c 3000 "$folder/wasm.out"
    echo "--- native stderr"; head -c 3000 "$folder/native.err"
    echo "--- wasm stderr"; head -c 3000 "$folder/wasm.err"
    echo "--- native files"; cat "$folder/native.list"
    echo "--- wasm files"; cat "$folder/wasm.list"
  fi
}

if want basics; then
echo "::group::commands without a script"
for module in "$work/bob.plain.wasm" "$work/bob.wasm"; do
  echo "module $(basename "$module")"
  SHOW=yes run_case version /dev/null version
  run_case help /dev/null --help
  run_case spec /dev/null spec
  run_case spec.all /dev/null spec all
  run_case unknown /dev/null nothing
  run_case none /dev/null
done
echo "::endgroup::"

echo "::group::one solid"
mkdir -p scripts.d
echo 'b = box(1, 1, 1)' > scripts.d/box.pipe
for module in "$work/bob.plain.wasm" "$work/bob.wasm"; do
  echo "module $(basename "$module")"
  SHOW=yes run_case box.stdin scripts.d/box.pipe eval --json -
  given=(scripts.d/box.pipe)
  SHOW=yes run_case box.file /dev/null eval --json box.pipe
  SHOW=yes run_case box.text /dev/null eval box.pipe
  run_case box.glb /dev/null eval --json --out box.glb --out box.stl --out box.obj box.pipe
  run_case missing /dev/null eval --json absent.pipe
  given=()
done
cp runs/box.glb/native/box.stl runs/box.glb/native/box.obj scripts.d/
given=(scripts.d/box.stl scripts.d/box.obj)
SHOW=yes run_case inspect.stl /dev/null inspect box.stl
run_case inspect.obj /dev/null inspect box.obj
given=()
echo "::endgroup::"
fi

if want tasks; then
echo "::group::bob's bench/tasks"
for script in bob/bench/tasks/*.pipe; do
  name=$(basename "$script" .pipe)
  given=("$script")
  run_case "task.$name" /dev/null eval --json --out "$name.glb" "$name.pipe"
done
given=()
echo "::endgroup::"
fi

if want cases; then
echo "::group::bob's bench/cases"
for script in bob/bench/cases/*.pipe; do
  name=$(basename "$script" .pipe)
  given=("$script")
  run_case "case.$name" /dev/null eval --json --out "$name.glb" "$name.pipe"
done
given=()
echo "::endgroup::"
fi

if want examples; then
echo "::group::bob's examples, every part to a file"
for script in bob/examples/*.pipe; do
  name=$(basename "$script" .pipe)
  given=("$script")
  run_case "example.$name" /dev/null eval --json --scene --out "$name.glb" --out "$name.stl" --out "$name.obj" "$name.pipe"
done
given=()
echo "::endgroup::"
fi

mkdir -p scripts.d
if want pictures; then
echo "::group::small pictures"
printf 'b = box(1, 1, 1)\nrender(size=(64, 36), spp=4)\n' > scripts.d/picture.pipe
printf 'b = box(1, 1, 1)\nrender(size=(64, 36), spp=4, threads=1)\n' > scripts.d/one.pipe
printf 'b = box(1, 1, 1)\nrender(size=(64, 36), spp=4, threads=3)\n' > scripts.d/three.pipe
printf 'b = box(1, 1, 1)\nrender(size=(64, 36), spp=4, transparent=true)\n' > scripts.d/clear.pipe
printf 'b = box(1, 1, 1) | rot(0, 0, 90 * t)\nrender(size=(64, 36), spp=4, frames=3, fps=10)\n' > scripts.d/turning.pipe
for module in "$work/bob.plain.wasm" "$work/bob.wasm"; do
  echo "module $(basename "$module")"
  given=(scripts.d/one.pipe)
  SHOW=yes run_case picture.one /dev/null render --out one.png one.pipe
  given=(scripts.d/three.pipe)
  SHOW=yes run_case picture.three /dev/null render --out three.png three.pipe
  given=(scripts.d/picture.pipe)
  SHOW=yes run_case picture.every /dev/null eval --json --render picture.png --out picture.glb picture.pipe
  given=(scripts.d/clear.pipe)
  run_case picture.clear /dev/null render --out clear.png clear.pipe
  given=(scripts.d/turning.pipe)
  run_case picture.frames /dev/null render --out turning.png turning.pipe
  run_case picture.gif /dev/null render --out turning.gif --out turning.y4m turning.pipe
  given=()
done
echo "::endgroup::"
fi

if want drawn; then
echo "::group::bob's examples, drawn small"
for script in bob/examples/*.pipe; do
  name=$(basename "$script" .pipe)
  given=("$script")
  run_case "drawn.$name" /dev/null render --out "$name.png" --size 160x90 --spp 8 --frames 1 "$name.pipe"
done
given=()
echo "::endgroup::"
fi

cp bob/examples/studio_product.pipe scripts.d/product.pipe
{ cat bob/examples/studio_product.pipe; echo 'render(threads=1)'; } > scripts.d/product1.pipe

if want time; then
echo "::group::time of a larger picture"
given=(scripts.d/product1.pipe)
SHOW=yes run_case time.one /dev/null render --out product1.png --size 320x240 --spp 16 product1.pipe
given=(scripts.d/product.pipe)
SHOW=yes run_case time.every /dev/null render --out product.png --size 320x240 --spp 16 product.pipe
SHOW=yes run_case time.larger /dev/null render --out product.png --size 640x480 --spp 32 product.pipe
given=(bob/examples/alpine_valley.pipe)
run_case time.terrain /dev/null eval --json alpine_valley.pipe
given=()
echo "::endgroup::"
fi

if want speed; then
echo "::group::the multiply-add of the host: exact with big integers, as it is now, and not exact"
rm -rf host.exact host.loose
cp -r "$here/host" host.exact
cp -r "$here/host" host.loose
sed -i 's/return fusedDouble(a, b, c);/return fused(a, b, c, 53, -1074, 1023);/' host.exact/host.mjs
sed -i 's/return fusedDouble(a, b, c);/return a * b + c;/' host.loose/host.mjs
for copy in host.exact host.loose; do
  if cmp -s "$here/host/host.mjs" $copy/host.mjs; then
    echo "$copy is the host as it is" >&2
    exit 1
  fi
done
for host in "$work/host.exact" "$here/host" "$work/host.loose"; do
  echo "host $host"
  [ "$host" != "$work/host.loose" ] || before=$failed
  given=(scripts.d/product1.pipe)
  run_case speed.one /dev/null render --out product1.png --size 160x120 --spp 16 product1.pipe
  given=(scripts.d/product.pipe)
  run_case speed.every /dev/null render --out product.png --size 160x120 --spp 16 product.pipe
  given=(bob/examples/alpine_valley.pipe)
  run_case speed.terrain /dev/null eval --json alpine_valley.pipe
  given=(bob/bench/tasks/pipe_tee.pipe)
  run_case speed.task /dev/null eval --json pipe_tee.pipe
  given=()
done
host=$here/host
failed=$before
echo "::endgroup::"
fi

if want profile; then
echo "::group::where the time of a picture goes"
cat > top.mjs <<'JS'
import { readFileSync, readdirSync } from 'node:fs';

const folder = process.argv[2];
for (const name of readdirSync(folder).sort()) {
  const profile = JSON.parse(readFileSync(`${folder}/${name}`));
  const frames = new Map(profile.nodes.map((node) => [node.id, node.callFrame]));
  const time = new Map();
  let total = 0;
  profile.samples.forEach((id, index) => {
    const frame = frames.get(id);
    const key = frame.functionName || '(anonymous)';
    time.set(key, (time.get(key) ?? 0) + profile.timeDeltas[index]);
    total += profile.timeDeltas[index];
  });
  const top = [...time.entries()].sort((a, b) => b[1] - a[1]).slice(0, 40);
  console.log(`${name}: ${(total / 1000).toFixed(0)} ms in ${time.size} functions`);
  for (const [key, micros] of top) console.log(`  ${(100 * micros / total).toFixed(1)}%  ${key.slice(0, 150)}`);
}
JS
for module in "$work/bob.plain.wasm" "$work/bob.wasm"; do
  echo "module $(basename "$module")"
  rm -rf profile
  mkdir -p profile
  node --cpu-prof --cpu-prof-dir="$work/profile" "$here/host/node.mjs" --file product1.pipe=scripts.d/product1.pipe \
    "$module" render --out product1.png --size 160x120 --spp 16 product1.pipe || true
  ls -l profile
  node top.mjs profile || true
done
module=$work/bob.wasm
echo "::endgroup::"

echo "::group::how many times the host is asked for a multiply-add"
rm -rf host.count
cp -r "$here/host" host.count
sed -i 's/return fusedDouble(a, b, c);/tick(); return fusedDouble(a, b, c);/' host.count/host.mjs
cat >> host.count/host.mjs <<'JS'
let ticks = 0;
function tick() {
  ticks += 1;
  if (ticks % 5000000 === 0) process.stderr.write(`multiply-adds asked of the host by one thread: ${ticks}\n`);
}
JS
node host.count/node.mjs --file product1.pipe=scripts.d/product1.pipe \
  "$module" render --out product1.png --size 160x120 --spp 16 product1.pipe 2>&1 | tail -n 4 || true
node host.count/node.mjs --file alpine_valley.pipe=bob/examples/alpine_valley.pipe \
  "$module" eval --scene --out a.glb --out a.stl --out a.obj alpine_valley.pipe 2>&1 | tail -n 3 || true
echo "::endgroup::"

echo "::group::wider inlining in wasm-opt"
started=$(date +%s%N)
PATH=$PWD/binaryen/bin:$PATH "$here/scripts/optimize.sh" bob.plain.wasm bob.wide.wasm -O4 \
  --always-inline-max-function-size=200 --flexible-inline-max-function-size=200 --inline-functions-with-loops
echo "wasm-opt: $(millis "$started") ms"
wc -c bob.wasm bob.wide.wasm
given=(scripts.d/product1.pipe)
for module in "$work/bob.wasm" "$work/bob.wide.wasm"; do
  echo "module $(basename "$module")"
  run_case wide.one /dev/null render --out product1.png --size 160x120 --spp 16 product1.pipe
done
given=()
module=$work/bob.wasm
echo "::endgroup::"
fi

echo "cases: $cases, the same as the native binary: $agreed"
exit $failed
