use crate::candidate::Candidate;
use crate::runner::RunOutput;

#[derive(Debug, Clone)]
pub struct VerificationResult {
    pub is_valid: bool,
    pub sir_invariants_passed: bool,
    pub differential_equivalence_passed: bool,
    pub failure_reason: Option<String>,
}

pub struct EquivalenceVerifier;

impl EquivalenceVerifier {
    /// Validates SIR invariants prior to compilation (Specification 05, ACE-001)
    pub fn verify_sir_invariants(candidate: &Candidate) -> Result<(), String> {
        let diagnostics = syntra_sir::verify_module(&candidate.sir_module);
        if !diagnostics.is_empty() {
            let mut msgs = Vec::new();
            for d in diagnostics {
                msgs.push(format!("[{}] {}", d.code, d.message));
            }
            return Err(format!("SIR Invariant Violations: {}", msgs.join("; ")));
        }
        Ok(())
    }

    /// Performs differential testing comparing candidate execution with baseline (ACE-001, ACE-004)
    pub fn verify_differential_equivalence(
        candidate: &Candidate,
        baseline_output: &RunOutput,
        candidate_output: &RunOutput,
    ) -> VerificationResult {
        // 1. Check SIR invariants
        let sir_invariants_passed = Self::verify_sir_invariants(candidate).is_ok();
        if !sir_invariants_passed {
            return VerificationResult {
                is_valid: false,
                sir_invariants_passed: false,
                differential_equivalence_passed: false,
                failure_reason: Some("SIR invariant verification failed".to_string()),
            };
        }

        // 2. Check for candidate timeout
        if candidate_output.timed_out {
            return VerificationResult {
                is_valid: false,
                sir_invariants_passed: true,
                differential_equivalence_passed: false,
                failure_reason: Some(format!(
                    "Candidate execution timed out (duration: {:?})",
                    candidate_output.duration
                )),
            };
        }

        // A missing exit code means the process was terminated by a signal. Treat
        // that as an execution failure even when the baseline was terminated the
        // same way; two crashes are not evidence of semantic equivalence.
        if baseline_output.exit_code.is_none() {
            return VerificationResult {
                is_valid: false,
                sir_invariants_passed: true,
                differential_equivalence_passed: false,
                failure_reason: Some(
                    "Baseline execution terminated without an exit code".to_string(),
                ),
            };
        }
        if candidate_output.exit_code.is_none() {
            return VerificationResult {
                is_valid: false,
                sir_invariants_passed: true,
                differential_equivalence_passed: false,
                failure_reason: Some(
                    "Candidate execution terminated without an exit code".to_string(),
                ),
            };
        }

        // 3. Check exit code equivalence
        if candidate_output.exit_code != baseline_output.exit_code {
            return VerificationResult {
                is_valid: false,
                sir_invariants_passed: true,
                differential_equivalence_passed: false,
                failure_reason: Some(format!(
                    "Exit code mismatch: expected {:?}, got {:?}",
                    baseline_output.exit_code, candidate_output.exit_code
                )),
            };
        }

        // 4. Check stdout equivalence byte-for-byte
        if candidate_output.stdout != baseline_output.stdout {
            return VerificationResult {
                is_valid: false,
                sir_invariants_passed: true,
                differential_equivalence_passed: false,
                failure_reason: Some("Standard output diverged from baseline".to_string()),
            };
        }

        // 5. Check stderr equivalence byte-for-byte. Diagnostics are observable output too.
        if candidate_output.stderr != baseline_output.stderr {
            return VerificationResult {
                is_valid: false,
                sir_invariants_passed: true,
                differential_equivalence_passed: false,
                failure_reason: Some("Standard error diverged from baseline".to_string()),
            };
        }

        VerificationResult {
            is_valid: true,
            sir_invariants_passed: true,
            differential_equivalence_passed: true,
            failure_reason: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::candidate::CandidateGenerator;
    use std::time::Duration;
    use syntra_sir::lower_and_verify;

    fn valid_candidate() -> Candidate {
        let program = syntra_syntax::parse("func main(): int { return 0; }")
            .expect("test program should parse");
        let module = lower_and_verify(&program).expect("test program should lower to valid SIR");
        CandidateGenerator::generate_candidates(&module)
            .into_iter()
            .next()
            .expect("baseline candidate should exist")
    }

    fn output(stderr: &str) -> RunOutput {
        RunOutput {
            stdout: "same stdout".to_string(),
            stderr: stderr.to_string(),
            exit_code: Some(0),
            duration: Duration::from_millis(1),
            timed_out: false,
        }
    }

    #[test]
    fn differential_verifier_rejects_stderr_divergence() {
        let candidate = valid_candidate();
        let result = EquivalenceVerifier::verify_differential_equivalence(
            &candidate,
            &output("baseline diagnostic"),
            &output("candidate diagnostic"),
        );

        assert!(!result.is_valid);
        assert!(!result.differential_equivalence_passed);
        assert_eq!(
            result.failure_reason.as_deref(),
            Some("Standard error diverged from baseline")
        );
    }

    #[test]
    fn differential_verifier_accepts_matching_stderr() {
        let candidate = valid_candidate();
        let result = EquivalenceVerifier::verify_differential_equivalence(
            &candidate,
            &output("same diagnostic"),
            &output("same diagnostic"),
        );

        assert!(result.is_valid);
        assert!(result.differential_equivalence_passed);
    }

    #[test]
    fn differential_verifier_rejects_matching_signal_terminations() {
        let candidate = valid_candidate();
        let mut signal_terminated = output("same diagnostic");
        signal_terminated.exit_code = None;

        let result = EquivalenceVerifier::verify_differential_equivalence(
            &candidate,
            &signal_terminated,
            &signal_terminated,
        );

        assert!(!result.is_valid);
        assert!(!result.differential_equivalence_passed);
        assert_eq!(
            result.failure_reason.as_deref(),
            Some("Baseline execution terminated without an exit code")
        );
    }

    #[test]
    fn differential_verifier_rejects_candidate_signal_termination() {
        let candidate = valid_candidate();
        let baseline = output("same diagnostic");
        let mut signal_terminated = output("same diagnostic");
        signal_terminated.exit_code = None;

        let result = EquivalenceVerifier::verify_differential_equivalence(
            &candidate,
            &baseline,
            &signal_terminated,
        );

        assert!(!result.is_valid);
        assert!(!result.differential_equivalence_passed);
        assert_eq!(
            result.failure_reason.as_deref(),
            Some("Candidate execution terminated without an exit code")
        );
    }
}
