#!/usr/bin/env bash
# Run the CLAUDE.md workspace-facts check with its mutants, then pin the required CI step that runs
# this file. A removed or neutralised step would run no check at all, and the check cannot see its
# own call site, so the pin lives here. The workflow is parsed (Psych `safe_load_file`,
# `aliases: false`), never matched as text.
#
# Usage: test-claude-md-workspace-facts.sh [ci.yml]
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
python3 "${ROOT}/scripts/ci/check-claude-md-workspace-facts.py" --self-test
python3 "${ROOT}/scripts/ci/check-claude-md-workspace-facts.py"
ruby -ryaml - "${1:-${ROOT}/.github/workflows/ci.yml}" <<'RUBY'
path = ARGV.fetch(0)
ci = YAML.safe_load_file(path, aliases: false)
want = {
  'name' => 'Verify CLAUDE.md workspace facts',
  'shell' => 'bash',
  'run' => 'bash scripts/ci/test-claude-md-workspace-facts.sh',
}.freeze
callers_of = lambda do |doc|
  steps = doc.is_a?(Hash) && doc['jobs'].is_a?(Hash) && doc['jobs']['ci'].is_a?(Hash) ? Array(doc['jobs']['ci']['steps']) : []
  steps.select { |s| s.is_a?(Hash) && s['name'] == want['name'] }
end
abort "FAIL [ci-callsite] required CI job `ci` must run #{want.inspect} exactly once, got #{callers_of.call(ci).inspect}" unless callers_of.call(ci) == [want]
step_of = ->(doc) { doc['jobs']['ci']['steps'].find { |s| s.is_a?(Hash) && s['name'] == want['name'] } }
{
  'ci-callsite-removed' => ->(doc) { doc['jobs']['ci']['steps'].delete(step_of.call(doc)) },
  'ci-callsite-or-true' => ->(doc) { step_of.call(doc)['run'] += ' || true' },
  'ci-callsite-if-false' => ->(doc) { step_of.call(doc)['if'] = 'false' },
  'ci-callsite-continue-on-error' => ->(doc) { step_of.call(doc)['continue-on-error'] = true },
}.each do |name, mutate|
  mutated = Marshal.load(Marshal.dump(ci))
  mutate.call(mutated)
  abort "FAIL mutant #{name} kept the CI call site valid" if callers_of.call(mutated) == [want]
  puts "ok    #{name} -> ci-callsite"
end
puts 'claude-md workspace facts CI call site pinned'
RUBY
