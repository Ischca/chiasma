use super::*;

#[derive(Debug, Clone, PartialEq, Eq)]
struct Entry {
    id: String,
    target: String,
    fingerprint: String,
    status: ApprovalStatus,
    created_at_epoch: u64,
    resolved_at_epoch: Option<u64>,
}

impl Entry {
    fn new(id: &str, target: &str, fingerprint: &str) -> Self {
        Self {
            id: id.to_string(),
            target: target.to_string(),
            fingerprint: fingerprint.to_string(),
            status: ApprovalStatus::Pending,
            created_at_epoch: 0,
            resolved_at_epoch: None,
        }
    }
}

impl ApprovalEntry for Entry {
    fn id(&self) -> &str {
        &self.id
    }

    fn snapshot_fingerprint(&self) -> &str {
        &self.fingerprint
    }

    fn status(&self) -> ApprovalStatus {
        self.status
    }

    fn set_pending(&mut self, created_at_epoch: u64) {
        self.status = ApprovalStatus::Pending;
        self.created_at_epoch = created_at_epoch;
    }

    fn invalidate(&mut self, now_epoch: u64) {
        self.status = ApprovalStatus::Invalidated;
        self.resolved_at_epoch = Some(now_epoch);
    }
}

#[test]
fn check_gate_covers_all_authority_pause_enabled_and_approval_combinations() {
    let authorities = [Authority::Disabled, Authority::Suggest, Authority::Automatic];
    for paused in [false, true] {
        for enabled in [false, true] {
            for authority in authorities {
                for explicit_approval in [false, true] {
                    let expected = if paused {
                        Err(GateDenied::Paused)
                    } else if !enabled {
                        Err(GateDenied::Disabled)
                    } else {
                        match authority {
                            Authority::Disabled => Err(GateDenied::Denied),
                            Authority::Suggest if !explicit_approval => {
                                Err(GateDenied::ApprovalRequired)
                            }
                            Authority::Suggest | Authority::Automatic => Ok(()),
                        }
                    };
                    assert_eq!(
                        check_gate(paused, enabled, authority, explicit_approval),
                        expected
                    );
                }
            }
        }
    }
}

#[test]
fn effective_authority_never_exceeds_parent_or_enabled_state() {
    let authorities = [Authority::Disabled, Authority::Suggest, Authority::Automatic];
    for parent in authorities {
        for requested in authorities {
            assert_eq!(
                effective_authority(false, parent, requested),
                Authority::Disabled
            );
        }
    }

    assert_eq!(
        effective_authority(true, Authority::Disabled, Authority::Automatic),
        Authority::Disabled
    );
    assert_eq!(
        effective_authority(true, Authority::Suggest, Authority::Automatic),
        Authority::Suggest
    );
    assert_eq!(
        effective_authority(true, Authority::Automatic, Authority::Suggest),
        Authority::Suggest
    );
    assert_eq!(
        effective_authority(true, Authority::Automatic, Authority::Disabled),
        Authority::Disabled
    );
    assert_eq!(
        effective_authority(true, Authority::Automatic, Authority::Automatic),
        Authority::Automatic
    );
    assert_eq!(Authority::default(), Authority::Disabled);
}

#[test]
fn approval_enqueue_reuses_invalidates_and_blocks_settled_snapshots() {
    let mut entries = Vec::new();
    let first = enqueue_or_refresh_approval(
        &mut entries,
        Entry::new("a1", "pr:1", "sha-1"),
        100,
        10,
        |e| e.target == "pr:1",
    );
    assert_eq!(first, EnqueueOutcome::Inserted("a1".to_string()));

    let reused = enqueue_or_refresh_approval(
        &mut entries,
        Entry::new("a2", "pr:1", "sha-1"),
        110,
        10,
        |e| e.target == "pr:1",
    );
    assert_eq!(reused, EnqueueOutcome::Reused("a1".to_string()));
    assert_eq!(entries.len(), 1);

    let refreshed = enqueue_or_refresh_approval(
        &mut entries,
        Entry::new("a3", "pr:1", "sha-2"),
        120,
        10,
        |e| e.target == "pr:1",
    );
    assert_eq!(refreshed, EnqueueOutcome::Inserted("a3".to_string()));
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[1].status, ApprovalStatus::Invalidated);
    assert_eq!(entries[1].resolved_at_epoch, Some(120));

    for settled in [
        ApprovalStatus::Rejected,
        ApprovalStatus::Executed,
        ApprovalStatus::Failed,
    ] {
        let mut settled_entries = vec![Entry {
            status: settled,
            ..Entry::new("s1", "pr:2", "sha-x")
        }];
        let blocked = enqueue_or_refresh_approval(
            &mut settled_entries,
            Entry::new("s2", "pr:2", "sha-x"),
            200,
            10,
            |e| e.target == "pr:2",
        );
        assert_eq!(blocked, EnqueueOutcome::BlockedBySettled);
    }
}

#[test]
fn validate_approval_snapshot_handles_missing_match_and_drift() {
    let mut entries = vec![Entry::new("a1", "pr:7", "sha-old")];
    assert_eq!(
        validate_approval_snapshot(&mut entries, "missing", "sha-old", 10),
        Err(ValidateApprovalError::NotFound)
    );
    assert_eq!(
        validate_approval_snapshot(&mut entries, "a1", "sha-old", 10),
        Ok(0)
    );
    assert_eq!(
        validate_approval_snapshot(&mut entries, "a1", "sha-new", 20),
        Err(ValidateApprovalError::SnapshotMismatch)
    );
    assert_eq!(entries[0].status, ApprovalStatus::Invalidated);
    assert_eq!(entries[0].resolved_at_epoch, Some(20));
    assert_eq!(
        validate_approval_snapshot(&mut entries, "a1", "sha-new", 30),
        Err(ValidateApprovalError::NotFound)
    );
}

#[test]
fn auto_start_retry_blocked_enforces_cooldown_cap_reset_and_clock_rollback() {
    let failed = |ts| AutoStartAttempt {
        outcome: AutoStartOutcome::Failed,
        timestamp_epoch: ts,
    };
    let executed = |ts| AutoStartAttempt {
        outcome: AutoStartOutcome::Executed,
        timestamp_epoch: ts,
    };

    // 299s vs 300s boundary
    assert!(auto_start_retry_blocked([failed(1_000)], 1_299));
    assert!(!auto_start_retry_blocked([failed(1_000)], 1_300));

    // Clock rollback (now < last failure timestamp) fails closed
    assert!(auto_start_retry_blocked([failed(1_000)], 900));

    // 2 failures vs 3 failures
    assert!(!auto_start_retry_blocked(
        [failed(2_000), failed(1_000)],
        2_300
    ));
    assert!(auto_start_retry_blocked(
        [failed(3_000), failed(2_000), failed(1_000)],
        3_300
    ));

    // Reset after a successful execution
    assert!(!auto_start_retry_blocked(
        [
            failed(4_000),
            failed(3_000),
            executed(2_500),
            failed(2_000),
            failed(1_000),
        ],
        4_300
    ));
}
