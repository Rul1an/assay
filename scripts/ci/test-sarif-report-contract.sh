#!/usr/bin/env bash
# Execute the security workflow's actual shell blocks with a synthetic validator.
# No builds, real credentials, network calls or Security-tab uploads. The uploader's
# condition is pinned below; GitHub's SARIF schema validation is not simulated.
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
ruby -ryaml -rjson -ropen3 -rtmpdir -rfileutils - "$ROOT" "${1:-}" "${2:-}" <<'RUBY'
root, override, ci_override = ARGV
path = override.empty? ? "#{root}/.github/workflows/assay-security.yml" : override
load_workflow = ->(file) {
  YAML.parse_file(file).each do |node|
    next unless node.is_a?(Psych::Nodes::Mapping)
    keys = node.children.each_slice(2).map { |key, _| key.value }
    abort "FAIL: duplicate workflow key in #{file}" unless keys.uniq.size == keys.size
  end
  YAML.safe_load_file(file, aliases: false)
}
doc = load_workflow.call(path)
steps = doc.fetch('jobs').fetch('security-check').fetch('steps')
find = ->(name) {
  matches = steps.select { |s| s['name'] == name }
  abort "FAIL: expected one #{name} step" unless matches.size == 1
  matches.first
}
validate = find.call('Validate (SARIF)')
upload = find.call('Upload SARIF to GitHub Security')
gate = find.call('Validate (gate)')
failures = []
check = ->(ok, message) { failures << message unless ok }

# Deliberate whitespace and UTF-8: compare original bytes, not parsed equivalence.
clean = "{\n  \"version\": \"2.1.0\", \"runs\": [{\"tool\": {\"driver\": {\"name\": \"assay\"}}, \"results\": []}]\n}\n"
finding = clean.sub('"results": []', '"results": [{"ruleId":"SYNTHETIC","message":{"text":"café"}}]')
cases = [
  ['clean', clean, 0, true, 0],
  ['warning', finding, 0, true, 0],
  ['finding', finding, 1, true, 1],
  ['config-error-with-report', finding, 2, true, 1],
  ['missing-on-success', nil, 0, false, 1],
  ['missing-on-error', nil, 2, false, 1],
  ['empty', '', 0, false, 1],
  ['truncated', '{"version":', 0, false, 1],
  ['truncated-on-error', '{"version":', 2, false, 1],
  ['wrong-envelope', '[]', 0, false, 1],
  ['empty-runs', '{"version":"2.1.0","runs":[]}', 0, false, 1],
  ['missing-results', clean.sub(', "results": []', ''), 0, false, 1],
  ['missing-driver', clean.sub('"driver"', '"other"'), 0, false, 1],
  ['invalid-version', clean.sub('2.1.0', '1.0.0'), 0, false, 1],
  ['stale-report', nil, 0, false, 1],
]
cases.each do |name, bytes, rc, ready, gate_rc|
  before = failures.size
  Dir.mktmpdir('sarif-contract-') do |dir|
    bin = "#{dir}/bin"
    FileUtils.mkdir_p(bin)
    File.binwrite("#{dir}/fixture", bytes) unless bytes.nil?
    File.binwrite("#{dir}/results.sarif", clean) if name == 'stale-report'
    File.write("#{bin}/assay", <<~SH)
      #!/usr/bin/env bash
      set -euo pipefail
      printf '%s\\n' "$*" >> calls
      if [[ "$*" == *'--format sarif --output results.sarif' ]]; then
        if [[ -f fixture ]]; then cp fixture results.sarif; fi
        exit #{rc}
      fi
      # A second text validation must not mask a failed SARIF invocation.
      exit 0
    SH
    File.chmod(0o700, "#{bin}/assay")
    File.write("#{dir}/outputs", '')
    env = {'PATH' => "#{bin}:#{ENV.fetch('PATH')}", 'GITHUB_OUTPUT' => "#{dir}/outputs",
           'BASH_ENV' => nil, 'ENV' => nil}
    _, stderr, result = Open3.capture3(env, 'bash', '--noprofile', '--norc', '-eo', 'pipefail', '-c', validate.fetch('run'), chdir: dir)
    output = File.read("#{dir}/outputs").lines.map { |l| l.chomp.split('=', 2) }.to_h
    report = "#{dir}/results.sarif"
    check.call(bytes.nil? ? !File.exist?(report) : File.binread(report) == bytes.b, "#{name}: report bytes were replaced or fabricated")
    check.call((output['report_ready'] == 'true') == ready, "#{name}: incorrect report_ready")
    check.call(ready ? result.exitstatus == rc : !result.success?, "#{name}: wrong validator-step exit")
    check.call(ready || stderr.include?('SARIF report'), "#{name}: missing report diagnostic")
    gate_env = env.merge('VALIDATE_OUTCOME' => result.success? ? 'success' : 'failure',
                         'REPORT_READY' => output.fetch('report_ready', ''))
    _, _, final = Open3.capture3(gate_env, 'bash', '--noprofile', '--norc', '-eo', 'pipefail', '-c', gate.fetch('run'), chdir: dir)
    check.call(final.exitstatus == gate_rc, "#{name}: gate returned #{final.exitstatus}, expected #{gate_rc}")
    check.call(File.readlines("#{dir}/calls").size == 1, "#{name}: validation must run exactly once")
    check.call(bytes.nil? ? !File.exist?(report) : File.binread(report) == bytes.b, "#{name}: gate changed report bytes")
  end
  puts "#{failures.size == before ? 'ok' : 'FAIL'}: #{name}"
end

# Missing/skipped step outputs and the distinction between outcome and conclusion.
[['', ''], ['skipped', 'true'], ['cancelled', 'true'], ['failure', 'true'], ['success', '']].each do |outcome, ready|
  Dir.mktmpdir('sarif-gate-') do |dir|
    File.write("#{dir}/assay", "#!/usr/bin/env bash\nexit 0\n")
    File.chmod(0o700, "#{dir}/assay")
    _, _, result = Open3.capture3({'PATH' => "#{dir}:#{ENV.fetch('PATH')}",
                                  'VALIDATE_OUTCOME' => outcome, 'REPORT_READY' => ready, 'BASH_ENV' => nil, 'ENV' => nil},
                                  'bash', '-eo', 'pipefail', '-c', gate.fetch('run'), chdir: dir)
    check.call(!result.success?, "gate accepted outcome=#{outcome.inspect}, report_ready=#{ready.inspect}")
  end
end

# Closed local step shapes: decoy strings, skipped steps and swallowed failures
# cannot substitute for the producer -> upload -> verdict path. Not a YAML engine.
check.call(validate.keys.sort == %w[continue-on-error id name run shell].sort &&
           validate['id'] == 'validate' && validate['shell'] == 'bash' && validate['continue-on-error'] == true,
           'validator step wiring changed')
check.call(upload.keys.sort == %w[if name uses with].sort &&
           upload['if'] == "always() && steps.validate.outputs.report_ready == 'true'" &&
           upload['uses'].match?(%r{\Agithub/codeql-action/upload-sarif@[0-9a-f]{40}\z}) &&
           upload['with'] == {'sarif_file' => 'results.sarif'}, 'upload wiring changed')
check.call(gate.keys.sort == %w[env if name run shell].sort && gate['if'] == 'always()' &&
           gate['shell'] == 'bash' && gate['env'] == {
             'VALIDATE_OUTCOME' => '${{ steps.validate.outcome }}',
             'REPORT_READY' => '${{ steps.validate.outputs.report_ready }}'
           }, 'gate must consume actual outcome and report output without swallowing failures')
check.call(steps.index(validate) < steps.index(upload) && steps.index(upload) < steps.index(gate), 'step order changed')

# Pin the effective invocation in the existing required CI aggregate. Its job-level
# coverage is checked separately by check-ci-gate-coverage.py; no new YAML engine.
ci_path = ci_override.empty? ? "#{root}/.github/workflows/ci.yml" : ci_override
ci = load_workflow.call(ci_path)
contract = ci.fetch('jobs').fetch('ci').fetch('steps').select { |s| s['name'] == 'Verify SARIF report contract' }
check.call(contract == [{'name' => 'Verify SARIF report contract', 'shell' => 'bash',
                         'run' => 'bash scripts/ci/test-sarif-report-contract.sh'}],
           'required CI must execute the SARIF contract without skips or swallowed failures')

unless failures.empty?
  warn failures.map { |f| "FAIL: #{f}" }.join("\n")
  abort "SARIF contract failed (#{failures.size} assertions)"
end
puts 'SARIF report preservation and gate contract passed'
RUBY
