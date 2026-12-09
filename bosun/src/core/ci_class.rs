//! Why a CI run on main is red (spec section 9). Pure: the caller reads the jobs and passes them.
//! A timeout is never infra: PR code decides how a job dies, so only a run that never started
//! (`startup_failure`, no jobs) counts as infra.

/// What failed in a red run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Class {
    /// A named user step failed (also when the run was cancelled afterwards).
    Test,
    /// Only an aggregator job such as `ci-ok` failed; every other job was skipped
    /// (a green setup job from [`SETUP_JOBS`] aside).
    GateSkipped,
    /// The run was cancelled and a newer run of the same workflow and branch exists.
    CancelledSuperseded,
    /// The run never started: `startup_failure` and no jobs.
    InfraStartup,
    Unknown,
}

impl Class {
    pub fn as_str(self) -> &'static str {
        match self {
            Class::Test => "test",
            Class::GateSkipped => "gate-skipped",
            Class::CancelledSuperseded => "cancelled-superseded",
            Class::InfraStartup => "infra-startup",
            Class::Unknown => "unknown",
        }
    }
}

/// Setup jobs that run (and succeed) before every gated job, such as the change detector of
/// this repo's ci.yml. A green one does not stop `gate-skipped` (R3-04); a red one is a failure.
pub const SETUP_JOBS: &[&str] = &["detect"];

/// One job as the classifier reads it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct JobIn {
    pub name: String,
    /// The job's own conclusion (`success`, `failure`, `timed_out`, `cancelled`, `skipped`) or
    /// empty when unknown. A timed-out job counts as failed.
    pub conclusion: String,
    /// The first step that failed (`failure` or `timed_out`), if any.
    pub failed_step: Option<String>,
}

impl JobIn {
    fn failed(&self) -> bool {
        self.failed_step.is_some() || matches!(self.conclusion.as_str(), "failure" | "timed_out")
    }

    fn green_setup(&self) -> bool {
        self.conclusion == "success"
            && SETUP_JOBS.contains(&self.name.to_ascii_lowercase().as_str())
    }

    fn aggregator(&self) -> bool {
        let n = self.name.to_ascii_lowercase();
        n == "ci-ok" || n == "ci_ok" || n.ends_with("/ ci-ok")
    }
}

/// The first failed job (a user job before an aggregator).
pub fn first_failure(jobs: &[JobIn]) -> Option<&JobIn> {
    jobs.iter()
        .find(|j| j.failed() && !j.aggregator())
        .or_else(|| jobs.iter().find(|j| j.failed()))
}

pub fn classify(run_conclusion: &str, jobs: &[JobIn], newer_run_exists: bool) -> Class {
    if run_conclusion == "startup_failure" && jobs.is_empty() {
        return Class::InfraStartup;
    }
    if jobs.iter().any(|j| j.failed() && !j.aggregator()) {
        return Class::Test;
    }
    let aggregator_failed = jobs.iter().any(|j| j.failed() && j.aggregator());
    let others_skipped = jobs
        .iter()
        .filter(|j| !j.aggregator() && !j.green_setup())
        .all(|j| j.conclusion == "skipped");
    if aggregator_failed && others_skipped {
        return Class::GateSkipped;
    }
    if run_conclusion == "cancelled" && newer_run_exists {
        return Class::CancelledSuperseded;
    }
    Class::Unknown
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job(name: &str, conclusion: &str, step: Option<&str>) -> JobIn {
        JobIn {
            name: name.into(),
            conclusion: conclusion.into(),
            failed_step: step.map(Into::into),
        }
    }

    #[test]
    fn test_class_for_a_failed_user_step() {
        let jobs = [
            job("ci", "failure", Some("cargo test")),
            job("ci-ok", "failure", Some("check")),
        ];
        assert_eq!(classify("failure", &jobs, false), Class::Test);
        assert_eq!(first_failure(&jobs).unwrap().name, "ci");
    }

    #[test]
    fn gate_skipped_when_only_ci_ok_failed_and_the_rest_skipped() {
        let jobs = [
            job("ci-bosun", "skipped", None),
            job("ci-ok", "failure", Some("check")),
        ];
        assert_eq!(classify("failure", &jobs, false), Class::GateSkipped);
    }

    #[test]
    fn a_cancelled_run_with_a_failed_user_step_is_a_test_failure() {
        let jobs = [job("ci", "failure", Some("cargo test"))];
        assert_eq!(classify("cancelled", &jobs, true), Class::Test);
    }

    #[test]
    fn cancelled_needs_a_newer_run_to_mean_superseded() {
        let jobs = [job("ci", "cancelled", None)];
        assert_eq!(
            classify("cancelled", &jobs, true),
            Class::CancelledSuperseded
        );
        assert_eq!(classify("cancelled", &jobs, false), Class::Unknown);
    }

    #[test]
    fn a_timeout_is_never_infra() {
        let failed = [job("ci", "failure", Some("cargo test"))];
        assert_eq!(classify("timed_out", &failed, false), Class::Test);
        assert_eq!(classify("timed_out", &[], false), Class::Unknown);
        let cancelled = [job("ci", "cancelled", None)];
        assert_eq!(classify("timed_out", &cancelled, false), Class::Unknown);
    }

    #[test]
    fn infra_startup_needs_no_jobs() {
        assert_eq!(classify("startup_failure", &[], false), Class::InfraStartup);
        let jobs = [job("ci", "skipped", None)];
        assert_eq!(classify("startup_failure", &jobs, false), Class::Unknown);
    }

    #[test]
    fn ci_ok_failure_beside_a_green_job_is_unknown() {
        let jobs = [
            job("ci", "success", None),
            job("ci-ok", "failure", Some("check")),
        ];
        assert_eq!(classify("failure", &jobs, false), Class::Unknown);
    }

    #[test]
    fn gate_skipped_beside_a_green_setup_job() {
        let jobs = [
            job("detect", "success", None),
            job("ci-bosun", "skipped", None),
            job("ci-ok", "failure", Some("check")),
        ];
        assert_eq!(classify("failure", &jobs, false), Class::GateSkipped);
        let red_detect = [
            job("detect", "failure", Some("changes")),
            job("ci-ok", "failure", Some("check")),
        ];
        assert_eq!(classify("failure", &red_detect, false), Class::Test);
    }

    #[test]
    fn a_timed_out_job_is_a_failed_job() {
        let jobs = [
            job("ci", "timed_out", None),
            job("ci-ok", "failure", Some("check")),
        ];
        assert_eq!(classify("failure", &jobs, false), Class::Test);
        assert_eq!(first_failure(&jobs).unwrap().name, "ci");
    }

    #[test]
    fn a_failed_job_without_a_step_is_never_gate_skipped() {
        let jobs = [
            job("ci", "failure", None),
            job("ci-ok", "failure", Some("check")),
        ];
        assert_eq!(classify("failure", &jobs, false), Class::Test);
    }

    #[test]
    fn unknown_without_jobs() {
        assert_eq!(classify("failure", &[], false), Class::Unknown);
    }
}
