#!/usr/bin/env bash
# Contract for how .github/workflows/release.yml builds what it ships.
#
# 1. Every `cargo build` in a `run:` script carries `--locked`. Without it cargo may re-resolve
#    the dependency graph at release time, so a shipped binary need not match the Cargo.lock that
#    CI tested.
# 2. Every toolchain the workflow installs is the channel rust-toolchain.toml pins. The cargo
#    commands run inside the repository, where that file wins over the action's default, so
#    `toolchain: stable` installed one rustc, printed its version in the log, and compiled with
#    another.
#
# The workflow is parsed (Psych, aliases off), never matched as text, and each `run:` script is
# split into commands with shell comments dropped, so `--locked` moved into a comment counts as
# absent. The channel comes from rust-toolchain.toml itself; no toolchain version is written here.
# A `run:` step without `shell:` runs in pwsh on the Windows leg of the build matrix, so the
# reader also joins PowerShell's backtick-newline continuation, and since Windows environment
# names ignore case, RUSTUP_TOOLCHAIN is matched in any case and in any word of a script
# (`$env:RUSTUP_TOOLCHAIN = ...` included); only `RUSTUP_TOOLCHAIN=<channel>` passes.
#
# What it does not see: a build through a cargo wrapper or indirection (`$CARGO build`,
# `cross build`, `cargo zigbuild`), a rustc chosen through RUSTC or cargo configuration, a script
# the workflow calls (scripts/verify_lsm_docker.sh, scripts/ci/publish_idempotent.sh), a reusable
# workflow or composite action, and the toolchain maturin-action selects inside its container for
# the wheels. Moving the shipping compile into one of these fails [build-set], because the job
# then has no visible build; adding one beside the visible build does not.
# Words are matched over-inclusively: `cargo` anywhere in a command, including inside a quoted
# argument such as `bash -c "cargo build"`, counts as an invocation, so an `echo` that mentions
# a bare `cargo build` fails this contract rather than slipping past it.
#
# Usage:
#   test-release-build-pins-contract.sh              # validate release.yml
#   test-release-build-pins-contract.sh --self-test  # validate, then prove each guard bites
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
WORKFLOW="${ROOT}/.github/workflows/release.yml"
TOOLCHAIN_FILE="${ROOT}/rust-toolchain.toml"

fail() {
  echo "FAIL: $*" >&2
  exit 1
}

# The pinned channel, read the way rustup reads it: [toolchain] channel in rust-toolchain.toml.
read_channel() {
  python3 - "$1" <<'PY'
import sys
import tomllib

with open(sys.argv[1], "rb") as source:
    channel = tomllib.load(source).get("toolchain", {}).get("channel")
if not isinstance(channel, str) or not channel.strip():
    raise SystemExit(f"{sys.argv[1]} has no non-empty [toolchain] channel")
print(channel)
PY
}

validate() {
  local wf="$1" toolchain_file="$2" channel
  [[ -f "${wf}" ]] || fail "missing workflow ${wf}"
  [[ -f "${toolchain_file}" ]] || fail "missing ${toolchain_file}"
  channel="$(read_channel "${toolchain_file}")" || fail "cannot read the channel from ${toolchain_file}"

  LANG=C.UTF-8 LC_ALL=C.UTF-8 ruby -ryaml - "${wf}" "${channel}" <<'RUBY'
path, channel = ARGV
doc = YAML.safe_load_file(path, aliases: false)
abort "release.yml must be a mapping" unless doc.is_a?(Hash)
jobs = doc["jobs"]
abort "release.yml has no jobs mapping" unless jobs.is_a?(Hash)

# Jobs that build a shipped binary. Pinned so that moving a build behind a script or a variable,
# where the checks below cannot see it, fails here instead of leaving them nothing to check.
BUILD_JOBS = %w[build build-mcp-server-linux].freeze
# Actions that install a toolchain. setup-rust defaults its `toolchain` input to `stable`, so for
# these the input has to be stated, not only checked when present.
INSTALLERS = %w[dtolnay/rust-toolchain@ ./.github/actions/setup-rust actions-rs/toolchain@].freeze
# cargo global options that take a separate value, so the value is not read as the subcommand.
VALUE_OPTIONS = %w[--color --config -Z -C --explain].freeze

$problems = []
def problem(tag, message)
  $problems << "[#{tag}] #{message}"
end

# Split a shell script into commands (arrays of words). Quotes are removed, `#` at the start of a
# word ends the line, and newlines, `;`, `&`, `|`, `(`, `)`, `<` and `>` end a word; all but the
# redirections also end a command. Backslash-newline (POSIX) and backtick-newline (PowerShell)
# join lines. This is a reader for this contract, not a shell: it errs towards seeing more
# commands, never fewer.
def commands(script)
  cmds = [[]]
  word = nil
  quote = nil
  chars = script.chars
  i = 0
  flush = lambda do
    cmds.last << word unless word.nil?
    word = nil
  end
  while i < chars.length
    c = chars[i]
    if quote == "'"
      c == "'" ? quote = nil : word << c
    elsif quote == '"'
      if c == '"'
        quote = nil
      elsif c == "\\" && i + 1 < chars.length && ["\"", "\\", "$", "`", "\n"].include?(chars[i + 1])
        i += 1
        word << chars[i] unless chars[i] == "\n"
      else
        word << c
      end
    elsif c == "\\" && i + 1 < chars.length
      i += 1
      (word ||= +"") << chars[i] unless chars[i] == "\n"
    elsif c == "'" || c == '"'
      quote = c
      word ||= +""
    elsif c == "#" && word.nil?
      i += 1 while i < chars.length && chars[i] != "\n"
      next
    elsif c == "`" && chars[i + 1] == "\n"
      flush.call
      i += 1
    elsif c == " " || c == "\t"
      flush.call
    elsif c == "<" || c == ">"
      flush.call
    elsif ["\n", ";", "&", "|", "(", ")", "`"].include?(c)
      flush.call
      cmds << [] unless cmds.last.empty?
    else
      (word ||= +"") << c
    end
    i += 1
  end
  flush.call
  cmds.reject(&:empty?)
end

# Every command in a script, including those inside a quoted argument (`bash -c "cargo build"`).
def all_commands(script, depth = 0)
  return [] if depth > 4
  commands(script).flat_map do |words|
    nested = words.select { |w| w.match?(/\s/) }.flat_map { |w| all_commands(w, depth + 1) }
    [words] + nested
  end
end

def cargo_word?(word)
  base = word.split(%r{[/\\]}).last.to_s
  base == "cargo" || base == "cargo.exe"
end

# The cargo invocations in one command: [toolchain override or nil, subcommand, args before `--`].
def cargo_invocations(words)
  words.each_index.select { |i| cargo_word?(words[i]) }.map do |i|
    j = i + 1
    override = nil
    if words[j].to_s.start_with?("+")
      override = words[j][1..]
      j += 1
    end
    while j < words.length && words[j].start_with?("-")
      j += VALUE_OPTIONS.include?(words[j]) ? 2 : 1
    end
    rest = words[(i + 1)..]
    rest = rest.take_while { |w| w != "--" }
    [override, words[j], rest]
  end
end

# The toolchain a rustup command selects, or nil when it selects none.
def rustup_selection(words)
  i = words.index { |w| w.split(%r{[/\\]}).last.to_s.match?(/\Arustup(\.exe)?\z/) }
  return nil if i.nil?
  args = words[(i + 1)..].reject { |w| w.start_with?("-") }
  case args[0]
  when "run", "default", "install", "update" then args[1]
  when "override" then args[1] == "set" ? args[2] : nil
  when "toolchain" then %w[install link].include?(args[1]) ? args[2] : nil
  end
end

def check_env(scope, env, channel)
  return unless env.is_a?(Hash)
  env.each do |key, value|
    next unless key.to_s.upcase == "RUSTUP_TOOLCHAIN"
    next if key == "RUSTUP_TOOLCHAIN" && value == channel
    problem("toolchain-drift", "#{scope} env sets #{key}=#{value.inspect}, not RUSTUP_TOOLCHAIN=#{channel}")
  end
end

check_env("workflow", doc["env"], channel)
jobs_with_builds = []

jobs.each do |job_id, job|
  next unless job.is_a?(Hash)
  check_env("job #{job_id}", job["env"], channel)
  steps = job["steps"].is_a?(Array) ? job["steps"] : []
  installed_at = nil
  first_cargo_at = nil
  steps.each_with_index do |step, index|
    next unless step.is_a?(Hash)
    where = "job #{job_id} step #{index + 1} (#{(step["name"] || step["uses"] || "unnamed").to_s.inspect})"
    check_env(where, step["env"], channel)

    with = step["with"].is_a?(Hash) ? step["with"] : {}
    uses = step["uses"].to_s
    if INSTALLERS.any? { |prefix| uses.start_with?(prefix) }
      unless with.key?("toolchain")
        problem("toolchain-unstated", "#{where} installs a toolchain without stating it; #{uses.split("@").first} would pick its own")
      end
      installed_at ||= index
    end
    if with.key?("toolchain") && with["toolchain"] != channel
      problem("toolchain-drift", "#{where} installs toolchain #{with["toolchain"].inspect}, but rust-toolchain.toml pins #{channel}")
    end

    script = step["run"]
    next unless script.is_a?(String)
    all_commands(script).each do |words|
      selected = rustup_selection(words)
      if selected && selected != channel
        problem("toolchain-drift", "#{where} selects toolchain #{selected.inspect} through rustup, not the pinned #{channel}")
      end
      words.each do |w|
        next unless w.upcase.include?("RUSTUP_TOOLCHAIN")
        next if w == "RUSTUP_TOOLCHAIN=#{channel}"
        problem("toolchain-drift", "#{where} names #{w.inspect}; only RUSTUP_TOOLCHAIN=#{channel} is allowed")
      end
      cargo_invocations(words).each do |override, subcommand, args|
        first_cargo_at ||= index
        if override && override != channel
          problem("toolchain-drift", "#{where} runs cargo +#{override}, not the pinned #{channel}")
        end
        next unless %w[build b].include?(subcommand)
        jobs_with_builds << job_id
        next if args.include?("--locked")
        problem("unlocked-build", "#{where} runs `#{words.join(" ")}` without --locked")
      end
    end
  end
  if first_cargo_at && (installed_at.nil? || installed_at > first_cargo_at)
    problem("toolchain-missing", "job #{job_id} runs cargo before installing the pinned toolchain")
  end
end

got = jobs_with_builds.uniq.sort
unless got == BUILD_JOBS.sort
  problem("build-set", "jobs with a visible cargo build drifted: expected #{BUILD_JOBS.sort.inspect}, got #{got.inspect}")
end

if $problems.empty?
  puts "release-build-pins contract=passed (toolchain #{channel}; locked builds in #{got.join(", ")})"
else
  $problems.each { |line| warn "FAIL #{line}" }
  exit 1
end
RUBY
}

self_test() {
  validate "${WORKFLOW}" "${TOOLCHAIN_FILE}" >/dev/null || fail "release.yml does not pass the contract"
  # Global, not local: the EXIT trap runs after self_test returns, when a local is gone and
  # `set -u` would turn a passing self-test into exit 1.
  tmp="$(mktemp -d)"
  trap 'rm -rf "${tmp}"' EXIT

  # Mutate the parsed workflow, write it back, and require the named guard to refuse it.
  # A refusal for any other reason is not a bite: the expected tag must appear in the output.
  mutate() {
    local name="$1" tag="$2" toolchain_file="${3:-${TOOLCHAIN_FILE}}"
    local mutated="${tmp}/${name}.yml" out
    LANG=C.UTF-8 LC_ALL=C.UTF-8 ruby -ryaml - "${WORKFLOW}" "${mutated}" "${name}" <<'RUBY'
src, dst, mutation = ARGV
doc = YAML.safe_load_file(src, aliases: false)
jobs = doc.fetch("jobs")
step = ->(job, name) { jobs.fetch(job).fetch("steps").find { |s| s["name"] == name } || abort("no step #{name} in #{job}") }
build = step.call("build", "Build release binary")
unlocked = build.fetch("run").sub(" --locked", "")
abort "build step carries no --locked to remove" if unlocked == build["run"]
case mutation
when "locked-in-comment"
  build["run"] = "#{unlocked} # --locked"
when "locked-in-yaml-comment-line"
  build["run"] = "# cargo build --locked\n#{unlocked}\n"
when "locked-after-double-dash"
  build["run"] = "#{unlocked} -- --locked"
when "locked-in-continued-comment"
  build["run"] = "#{unlocked.sub(" --package", " \\\n  --package")} \\\n  # --locked\n"
when "second-build-step"
  steps = jobs.fetch("build").fetch("steps")
  steps.insert(steps.index(build) + 1, {"name" => "Build again", "run" => "cargo build --release --package assay-cli"})
when "alias-b"
  build["run"] = unlocked.sub("cargo build", "cargo b")
when "wrapped-in-bash-c"
  build["run"] = %(bash -c "#{unlocked}")
when "sudo-wrapper"
  build["run"] = "sudo -E #{unlocked}"
when "cargo-plus-stable"
  build["run"] = build.fetch("run").sub("cargo build", "cargo +stable build")
when "rustup-run-stable"
  build["run"] = "rustup run stable #{build.fetch("run")}"
when "rustup-override-stable"
  build["run"] = "rustup override set stable\n#{build.fetch("run")}"
when "rustup-toolchain-env-job"
  (jobs.fetch("build")["env"] ||= {})["RUSTUP_TOOLCHAIN"] = "stable"
when "rustup-toolchain-github-env"
  build["run"] = %(echo "RUSTUP_TOOLCHAIN=stable" >> "$GITHUB_ENV"\n#{build.fetch("run")})
when "pwsh-continued-second-step"
  steps = jobs.fetch("build").fetch("steps")
  steps.insert(steps.index(build) + 1, {"name" => "Build again", "run" => "cargo `\n  build --release --package assay-cli\n"})
when "rustup-toolchain-lowercase-job-env"
  (jobs.fetch("build")["env"] ||= {})["rustup_toolchain"] = "stable"
when "rustup-toolchain-lowercase-github-env"
  build["run"] = %(echo "rustup_toolchain=stable" >> "$GITHUB_ENV"\n#{build.fetch("run")})
when "rustup-toolchain-pwsh-env"
  build["run"] = %($env:RUSTUP_TOOLCHAIN = "stable"\n#{build.fetch("run")})
when "build-moved-to-script"
  build["run"] = "bash scripts/ci/build-release.sh"
when /\Astable-(.+)\z/
  install = jobs.fetch($1).fetch("steps").find { |s| s["uses"].to_s.start_with?("dtolnay/rust-toolchain@") }
  abort "no dtolnay install in #{$1}" unless install
  install.fetch("with")["toolchain"] = "stable"
when "toolchain-input-removed"
  jobs.fetch("build").fetch("steps").find { |s| s["uses"].to_s.start_with?("dtolnay/rust-toolchain@") }.fetch("with").delete("toolchain")
when "composite-default-stable"
  install = jobs.fetch("release").fetch("steps").find { |s| s["uses"].to_s.start_with?("dtolnay/rust-toolchain@") }
  install["uses"] = "./.github/actions/setup-rust"
  install.delete("with")
when "install-after-build"
  steps = jobs.fetch("build-mcp-server-linux").fetch("steps")
  install = steps.find { |s| s["uses"].to_s.start_with?("dtolnay/rust-toolchain@") }
  steps.delete(install)
  steps.push(install)
when "channel-bumped"
  # Workflow unchanged; the caller passes a toolchain file that pins a different channel.
else
  abort "unknown mutation #{mutation}"
end
File.write(dst, YAML.dump(doc))
RUBY
    if out="$(validate "${mutated}" "${toolchain_file}" 2>&1)"; then
      fail "mutation did not bite: ${name}"
    fi
    grep -qF "[${tag}]" <<<"${out}" || fail "mutation ${name} was refused, but not by [${tag}]: ${out}"
    echo "ok    ${name} -> [${tag}]"
  }

  # Positive controls: forms that keep --locked must pass, so the guards are not refusing
  # every rewrite of the step.
  control() {
    local name="$1" replacement="$2" mutated="${tmp}/control-${1}.yml"
    LANG=C.UTF-8 LC_ALL=C.UTF-8 ruby -ryaml - "${WORKFLOW}" "${mutated}" "${replacement}" <<'RUBY'
src, dst, replacement = ARGV
doc = YAML.safe_load_file(src, aliases: false)
build = doc.fetch("jobs").fetch("build").fetch("steps").find { |s| s["name"] == "Build release binary" }
build["run"] = replacement
File.write(dst, YAML.dump(doc))
RUBY
    validate "${mutated}" "${TOOLCHAIN_FILE}" >/dev/null 2>&1 || fail "control refused: ${name}"
    echo "ok    control ${name} passes"
  }

  local channel
  channel="$(read_channel "${TOOLCHAIN_FILE}")"
  control global-locked 'cargo --locked build --release --target ${{ matrix.target }} --package assay-cli'
  control continued-locked $'cargo build --release \\\n  --locked \\\n  --package assay-cli # build the CLI'
  control pwsh-continued-locked $'cargo build --release `\n  --locked --package assay-cli'
  control pinned-rustup-env "RUSTUP_TOOLCHAIN=${channel} cargo build --release --locked --package assay-cli"

  mutate locked-in-comment unlocked-build
  mutate locked-in-yaml-comment-line unlocked-build
  mutate locked-after-double-dash unlocked-build
  mutate locked-in-continued-comment unlocked-build
  mutate second-build-step unlocked-build
  mutate alias-b unlocked-build
  mutate wrapped-in-bash-c unlocked-build
  mutate sudo-wrapper unlocked-build
  mutate cargo-plus-stable toolchain-drift
  mutate rustup-run-stable toolchain-drift
  mutate rustup-override-stable toolchain-drift
  mutate rustup-toolchain-env-job toolchain-drift
  mutate rustup-toolchain-github-env toolchain-drift
  mutate pwsh-continued-second-step unlocked-build
  mutate rustup-toolchain-lowercase-job-env toolchain-drift
  mutate rustup-toolchain-lowercase-github-env toolchain-drift
  mutate rustup-toolchain-pwsh-env toolchain-drift
  mutate build-moved-to-script build-set
  local job
  for job in build build-mcp-server-linux release verify-lsm-blocking publish-crates; do
    mutate "stable-${job}" toolchain-drift
  done
  mutate toolchain-input-removed toolchain-unstated
  mutate composite-default-stable toolchain-unstated
  mutate install-after-build toolchain-missing

  printf '[toolchain]\nchannel = "1.0.0"\n' >"${tmp}/rust-toolchain.toml"
  mutate channel-bumped toolchain-drift "${tmp}/rust-toolchain.toml"

  echo "release-build-pins contract self-test=passed"
}

case "${1:-}" in
  --self-test) self_test ;;
  "") validate "${WORKFLOW}" "${TOOLCHAIN_FILE}" ;;
  *) fail "usage: $0 [--self-test]" ;;
esac
