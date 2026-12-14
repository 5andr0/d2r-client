// Active source workers and their last submitted GPU fence, including older menu sessions.
static JOBS: AtomicUsize = AtomicUsize::new(0);
pub(super) struct JobCustody;
impl JobCustody {
    pub(super) fn reserve() -> Self {
        JOBS.fetch_add(1, Ordering::AcqRel);
        Self
    }
}
impl Drop for JobCustody {
    fn drop(&mut self) {
        JOBS.fetch_sub(1, Ordering::AcqRel);
    }
}
