#!/usr/bin/env bash
# Bounded contract for Smoke Install: read-only job, strict test exit, JUnit artifact.
# Synthetic assay exercises the checked-in command; hosted CI proves the real actions.
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
ruby -ryaml -rjson -ropen3 -rtmpdir -rfileutils - "$ROOT" "${1:-}" "${2:-}" <<'RUBY'
root, override, ci_override = ARGV
load_workflow = ->(path) {
  YAML.parse_file(path).each do |node|
    next unless node.is_a?(Psych::Nodes::Mapping)
    keys = node.children.each_slice(2).map { |key, _| key.value }
    abort 'FAIL: duplicate workflow key' unless keys.uniq.size == keys.size
  end
  YAML.safe_load_file(path, aliases: false)
}
doc = load_workflow.call(override.empty? ? "#{root}/.github/workflows/smoke-install.yml" : override)
job = doc.fetch('jobs').fetch('assay')
failures = []
check = ->(ok, message) { failures << message unless ok }
permissions = job.fetch('permissions', doc['permissions'])
check.call(permissions.is_a?(Hash) && permissions['contents'] == 'read' &&
           permissions.values.all? { |v| %w[read none].include?(v) },
           'Smoke Install effective permissions must be explicit read-only with contents: read')
check.call(!job.key?('if') && !job.key?('continue-on-error'), 'Smoke Install job must run and propagate failure')
steps = job.fetch('steps')
find = ->(name) {
  matches = steps.select { |s| s['name'] == name }
  abort "FAIL: expected one #{name}" unless matches.size == 1
  matches.first
}
check.call(steps.none? { |s| s.fetch('uses', '').start_with?('dorny/test-reporter@') },
           'Smoke Install must not restore the optional write-capable reporter')
checkout = find.call('Checkout')
check.call(checkout.dig('with', 'persist-credentials') == false, 'checkout must not persist credentials')
run = find.call('Run Assay suite (strict + JUnit)')
check.call((run.keys - %w[name run shell]).empty? && run['shell'] == 'bash',
           'strict test must run in bash without condition, failure masking or overrides')
upload = find.call('Upload JUnit report artifact')
check.call(upload.fetch('uses', '').start_with?('actions/upload-artifact@') &&
           upload['if'] == 'always()' && !upload.key?('continue-on-error') &&
           upload.dig('with', 'name') == 'assay-junit' &&
           upload.dig('with', 'path') == 'reports/assay-junit.xml' &&
           upload.dig('with', 'retention-days') == 14 && steps.index(upload) > steps.index(run),
           'JUnit artifact must upload the test report after the test, also on failure')

# Run the actual workflow body. Check failure propagation and exact report bytes,
# including a positive control so a command that never runs cannot pass.
[0, 1, 2].each do |exit_code|
  Dir.mktmpdir('smoke-install-contract-') do |dir|
    bin = "#{dir}/bin"
    FileUtils.mkdir_p(bin)
    bytes = "<?xml version=\"1.0\"?>\n<testsuite name=\"café\" tests=\"1\"/>\n"
    File.binwrite("#{dir}/fixture.xml", bytes)
    File.write("#{bin}/assay", <<~BASH)
      #!/usr/bin/env bash
      set -eu
      printf '%s\\n' "$@" >> calls
      cp fixture.xml reports/assay-junit.xml
      exit #{exit_code}
    BASH
    File.chmod(0o700, "#{bin}/assay")
    env = {'PATH' => "#{bin}:#{ENV.fetch('PATH')}", 'BASH_ENV' => nil, 'ENV' => nil}
    _, _, result = Open3.capture3(env, 'bash', '--noprofile', '--norc', '-eo', 'pipefail',
                                 '-c', run.fetch('run'), chdir: dir)
    check.call(result.exitstatus == exit_code, "test exit #{exit_code} must be preserved")
    calls = "#{dir}/calls"
    check.call(File.exist?(calls) && File.readlines(calls, chomp: true) ==
               %w[ci --config tests/fixtures/contract/pass.yaml --strict --junit reports/assay-junit.xml],
               "case #{exit_code}: expected exactly one strict assay ci invocation with JUnit")
    report = "#{dir}/reports/assay-junit.xml"
    check.call(File.exist?(report) && File.binread(report) == bytes.b,
               "case #{exit_code}: preserve original JUnit bytes")
  end
end
ci = load_workflow.call(ci_override.empty? ? "#{root}/.github/workflows/ci.yml" : ci_override)
callers = ci.fetch('jobs').fetch('ci').fetch('steps').select { |s| s['name'] == 'Verify Smoke Install contract' }
check.call(callers == [{'name' => 'Verify Smoke Install contract', 'shell' => 'bash',
                        'run' => 'bash scripts/ci/test-smoke-install-contract.sh'}],
           'required CI must run the Smoke Install contract unconditionally')
abort failures.map { |f| "FAIL: #{f}" }.join("\n") unless failures.empty?
puts 'PASS: read-only Smoke Install; strict exits 0/1/2; original JUnit; required CI callsite'
RUBY
