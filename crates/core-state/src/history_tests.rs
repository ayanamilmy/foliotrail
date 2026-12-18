use super::*;

macro_rules! hist_ui {
    ($state:expr) => {
        match $state.history() {
            Some(ui) => ui,
            None => {
                assert!($state.history().is_some(), "history sheet should be open");
                return;
            }
        }
    };
}

fn note(id: u64, parents: Vec<u64>, kind: HistoryNoteKind, is_current: bool) -> HistoryNoteView {
    HistoryNoteView {
        id,
        parents,
        title: format!("状态 {id}"),
        subtitle: "说明".into(),
        time_label: format!("今天 1{id}:00"),
        created_ms: 1_000 + id as i64,
        kind,
        is_current,
        pinned: false,
        restored_from: None,
        auto_point: None,
        merged_from: None,
        counts: HistoryChangeCounts::default(),
    }
}

fn sample_overview() -> HistoryOverview {
    HistoryOverview {
        root_label: "D:/Photos".into(),
        current_branch: 1,
        notes: vec![
            note(1, Vec::new(), HistoryNoteKind::Initial, false),
            note(2, vec![1], HistoryNoteKind::Change, false),
            note(3, vec![2], HistoryNoteKind::RestorePoint, true),
            HistoryNoteView {
                id: 4,
                parents: vec![2],
                title: "另一种整理方案".into(),
                subtitle: "按拍摄地点分类".into(),
                time_label: "今天 11:30".into(),
                created_ms: 1_004,
                kind: HistoryNoteKind::Change,
                is_current: false,
                pinned: false,
                restored_from: None,
                auto_point: None,
                merged_from: None,
                counts: HistoryChangeCounts {
                    renamed: 12,
                    ..HistoryChangeCounts::default()
                },
            },
        ],
        branches: vec![
            HistoryBranchView {
                id: 1,
                name: "当前方案".into(),
                kind: HistoryBranchKind::Main,
                tip: 3,
                created_ms: 1_000,
            },
            HistoryBranchView {
                id: 2,
                name: "另一种方案".into(),
                kind: HistoryBranchKind::Alternative,
                tip: 4,
                created_ms: 1_004,
            },
        ],
        storage: HistoryStorageView {
            total_disk_bytes: 8_400_000,
            content_bytes: 6_000_000,
            metadata_bytes: 2_400_000,
            logical_bytes: 24_000_000,
            saved_bytes: 18_000_000,
            snapshot_count: 4,
            blob_count: 25,
        },
    }
}

fn loaded_state() -> AppState {
    let (mut state, _) = AppState::new(
        VfsPath::from_raw("D:/Photos"),
        VfsPath::volumes_root(),
        None,
    );
    state.dispatch(Action::OpenHistory);
    state.dispatch(Action::HistoryOverviewLoaded(Box::new(sample_overview())));
    state
}

#[test]
fn history_node_click_only_requests_a_preview_and_discards_stale_tokens() {
    let mut state = loaded_state();
    let ui = hist_ui!(state);
    assert_eq!(ui.selected_note, Some(3));
    assert!(ui.preview_loading);

    let effects = state.dispatch(Action::HistorySelectNote(2));
    let mut found = None;
    for effect in &effects {
        if let Effect::HistoryLoadPreview {
            snapshot_id,
            folder,
            token,
        } = effect
        {
            assert_eq!(*snapshot_id, 2);
            assert!(folder.is_empty());
            found = Some(*token);
        }
    }
    let token = found.unwrap_or(0);
    assert!(token > 0);
    assert!(effects
        .iter()
        .all(|effect| !matches!(effect, Effect::HistoryRestore { .. })));
    let ui = hist_ui!(state);
    assert_eq!(ui.selected_note, Some(2));
    assert!(ui.preview_rows.is_empty());
    assert!(ui.restore_plan.is_none());

    // A late answer for another token must not replace the current preview.
    let stale = state.dispatch(Action::HistoryPreviewLoaded {
        snapshot_id: 3,
        folder: String::new(),
        token: token.saturating_sub(1),
        rows: vec![HistoryFileRow {
            name: "stale.jpg".into(),
            ..HistoryFileRow::default()
        }],
        total_files: 1,
        total_bytes: 10,
    });
    assert!(stale.is_empty());
    assert!(hist_ui!(state).preview_rows.is_empty());

    let fresh = state.dispatch(Action::HistoryPreviewLoaded {
        snapshot_id: 2,
        folder: String::new(),
        token,
        rows: vec![HistoryFileRow {
            name: "photo.jpg".into(),
            path: "photo.jpg".into(),
            is_dir: false,
            size: 1234,
            modified_ms: 99,
        }],
        total_files: 1,
        total_bytes: 1234,
    });
    assert!(fresh
        .iter()
        .any(|effect| matches!(effect, Effect::InvalidateUi)));
    let ui = hist_ui!(state);
    assert!(!ui.preview_loading);
    assert_eq!(ui.preview_rows.len(), 1);
    assert_eq!(ui.preview_rows[0].name, "photo.jpg");
}

#[test]
fn destructive_restore_requires_an_impact_plan_and_explicit_confirmation() {
    let mut state = loaded_state();
    let effects = state.dispatch(Action::HistoryRequestRestore { target: 1 });
    assert!(matches!(
        effects.as_slice(),
        [
            Effect::HistoryPlanRestore { target: 1 },
            Effect::InvalidateUi
        ]
    ));
    let ui = hist_ui!(state);
    assert_eq!(ui.busy, Some(HistoryBusy::PlanningRestore));
    assert!(ui.restore_plan.is_none());
    assert_eq!(ui.selected_note, Some(3));

    let plan = HistoryRestorePlanView {
        target: 1,
        target_title: "初始状态".into(),
        target_time: "昨天 12:00".into(),
        counts: HistoryChangeCounts {
            added: 2,
            removed: 3,
            modified: 1,
            ..HistoryChangeCounts::default()
        },
        rows: vec![HistoryDiffRow {
            kind: Some(HistoryDiffKind::Removed),
            path: "new.txt".into(),
            ..HistoryDiffRow::default()
        }],
        required_bytes: 1_024,
        available_bytes: Some(10_000),
        ..HistoryRestorePlanView::default()
    };
    let effects = state.dispatch(Action::HistoryRestorePlanReady(Box::new(plan)));
    assert!(effects
        .iter()
        .any(|effect| matches!(effect, Effect::InvalidateUi)));
    assert!(hist_ui!(state).restore_plan.is_some());
    assert!(hist_ui!(state).busy.is_none());

    // Cannot dismiss while the confirmed apply is running.
    let confirm = state.dispatch(Action::HistoryConfirmRestore);
    assert!(matches!(
        confirm.as_slice(),
        [
            Effect::HistoryRestore { target: 1, .. },
            Effect::InvalidateUi
        ]
    ));
    assert_eq!(hist_ui!(state).busy, Some(HistoryBusy::Restoring));
    let closing = state.dispatch(Action::CloseHistory);
    assert!(closing.is_empty());
    assert!(state.history_open());

    let finished = state.dispatch(Action::HistoryOperationFinished {
        level: ToastLevel::Success,
        message: "Restored".into(),
    });
    assert!(finished
        .iter()
        .any(|effect| matches!(effect, Effect::InvalidateUi)));
    let ui = hist_ui!(state);
    assert!(ui.busy.is_none());
    assert!(ui.restore_plan.is_none());
    assert!(state
        .toast
        .as_ref()
        .is_some_and(|toast| toast.text == "Restored"));
    let close = state.dispatch(Action::CloseHistory);
    assert!(close
        .iter()
        .any(|effect| matches!(effect, Effect::InvalidateUi)));
    assert!(!state.history_open());
}

#[test]
fn restore_confirmation_refuses_unknown_metadata_or_insufficient_space() {
    let mut state = loaded_state();
    let _ = state.dispatch(Action::HistoryRequestRestore { target: 1 });
    state.dispatch(Action::HistoryRestorePlanReady(Box::new(
        HistoryRestorePlanView {
            target: 1,
            counts: HistoryChangeCounts {
                modified: 1,
                ..HistoryChangeCounts::default()
            },
            required_bytes: 500,
            available_bytes: Some(499),
            ..HistoryRestorePlanView::default()
        },
    )));
    let blocked = state.dispatch(Action::HistoryConfirmRestore);
    assert!(blocked
        .iter()
        .all(|effect| !matches!(effect, Effect::HistoryRestore { .. })));
    assert_eq!(hist_ui!(state).busy, None);
    let _ = state.dispatch(Action::HistoryCancelDialog);

    let _ = state.dispatch(Action::HistoryRequestRestore { target: 1 });
    state.dispatch(Action::HistoryRestorePlanReady(Box::new(
        HistoryRestorePlanView {
            target: 1,
            counts: HistoryChangeCounts {
                modified: 1,
                ..HistoryChangeCounts::default()
            },
            unknown_paths: vec!["a.txt — unsupported".into()],
            required_bytes: 10,
            available_bytes: Some(10_000),
            ..HistoryRestorePlanView::default()
        },
    )));
    let blocked = state.dispatch(Action::HistoryConfirmRestore);
    assert!(blocked
        .iter()
        .all(|effect| !matches!(effect, Effect::HistoryRestore { .. })));
}

#[test]
fn no_op_plan_cannot_be_confirmed_and_clicking_current_does_not_start_a_restore() {
    let mut state = loaded_state();
    let effects = state.dispatch(Action::HistoryRequestRestore { target: 3 });
    assert!(effects
        .iter()
        .all(|effect| !matches!(effect, Effect::HistoryPlanRestore { .. })));
    assert_eq!(hist_ui!(state).busy, None);

    let effect = state.dispatch(Action::HistoryRequestRestore { target: 1 });
    assert!(matches!(
        effect.as_slice(),
        [Effect::HistoryPlanRestore { .. }, ..]
    ));
    state.dispatch(Action::HistoryRestorePlanReady(Box::new(
        HistoryRestorePlanView {
            target: 1,
            ..HistoryRestorePlanView::default()
        },
    )));
    let confirm = state.dispatch(Action::HistoryConfirmRestore);
    assert!(confirm
        .iter()
        .all(|effect| !matches!(effect, Effect::HistoryRestore { .. })));
    assert_eq!(hist_ui!(state).busy, None);
}

#[test]
fn compare_mode_tracks_both_time_points_and_ignores_stale_answers() {
    let mut state = loaded_state();
    let effects = state.dispatch(Action::SetHistoryMode(HistoryMode::Compare));
    let token = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::HistoryLoadCompare { token, from, to } => {
                assert_eq!(*from, 2);
                assert_eq!(*to, 3);
                Some(*token)
            }
            _ => None,
        })
        .unwrap_or(0);
    assert!(token > 0);
    // In this state `active_parent(3)` is 2, so the compare defaults to (2, 3).
    let ui = hist_ui!(state);
    assert_eq!(ui.compare_from, Some(2));
    assert_eq!(ui.compare_to, Some(3));
    assert!(ui.compare_loading);

    let effects = state.dispatch(Action::HistoryCompareStep {
        side: HistoryCompareSide::From,
        delta: -1,
    });
    let (next_from, new_token) = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::HistoryLoadCompare { token, from, .. } => Some((*from, *token)),
            _ => None,
        })
        .unwrap_or((0, 0));
    assert_eq!(next_from, 1);
    assert!(new_token > token);

    let stale = state.dispatch(Action::HistoryCompareLoaded {
        token,
        from: 2,
        to: 3,
        rows: vec![HistoryDiffRow {
            path: "stale".into(),
            ..HistoryDiffRow::default()
        }],
        counts: HistoryChangeCounts::default(),
    });
    assert!(stale.is_empty());
    assert!(hist_ui!(state).compare_rows.is_empty());

    let effects = state.dispatch(Action::HistoryCompareLoaded {
        token: new_token,
        from: 1,
        to: 3,
        rows: vec![HistoryDiffRow {
            kind: Some(HistoryDiffKind::Added),
            path: "new.txt".into(),
            ..HistoryDiffRow::default()
        }],
        counts: HistoryChangeCounts {
            added: 1,
            ..HistoryChangeCounts::default()
        },
    });
    assert!(effects
        .iter()
        .any(|effect| matches!(effect, Effect::InvalidateUi)));
    let ui = hist_ui!(state);
    assert!(!ui.compare_loading);
    assert_eq!(ui.compare_rows.len(), 1);
    assert_eq!(ui.compare_counts.added, 1);

    let swap = state.dispatch(Action::HistoryCompareSwap);
    assert!(swap
        .iter()
        .any(|effect| matches!(effect, Effect::HistoryLoadCompare { from: 3, to: 1, .. })));
}

#[test]
fn undo_restore_and_merge_preview_both_go_through_impact_plans() {
    let mut state = loaded_state();
    let effects = state.dispatch(Action::HistoryRequestUndo { target: 2 });
    assert!(matches!(
        effects.first(),
        Some(Effect::HistoryPlanRestore { target: 2 })
    ));
    state.dispatch(Action::HistoryRestorePlanReady(Box::new(
        HistoryRestorePlanView {
            target: 2,
            target_kind: HistoryNoteKind::AutoRestorePoint,
            target_is_auto_point: true,
            counts: HistoryChangeCounts {
                modified: 2,
                ..HistoryChangeCounts::default()
            },
            ..HistoryRestorePlanView::default()
        },
    )));
    assert!(state
        .history()
        .and_then(|ui| ui.restore_plan.as_ref())
        .is_some_and(HistoryRestorePlanView::is_undo_of_restore));
    state.dispatch(Action::HistoryCancelDialog);

    let effects = state.dispatch(Action::HistoryRequestMerge { other: 4 });
    assert!(matches!(
        effects.first(),
        Some(Effect::HistoryPlanMerge { other: 4 })
    ));
    let plan = HistoryMergePlanView {
        other: 4,
        other_title: "另一种整理方案".into(),
        current_title: "状态 3".into(),
        conflicts: vec!["重复_01.jpg".into()],
        counts: HistoryChangeCounts {
            modified: 1,
            ..HistoryChangeCounts::default()
        },
        ..HistoryMergePlanView::default()
    };
    state.dispatch(Action::HistoryMergePlanReady(Box::new(plan)));
    assert!(hist_ui!(state).merge_plan.is_some());
    // Conflicted merges must not accept the "clean" confirmation path.
    let ignored = state.dispatch(Action::HistoryConfirmMerge {
        policy: HistoryMergeChoice::Clean,
    });
    assert!(ignored
        .iter()
        .all(|effect| !matches!(effect, Effect::HistoryMerge { .. })));
    let accepted = state.dispatch(Action::HistoryConfirmMerge {
        policy: HistoryMergeChoice::TakeOther,
    });
    assert!(accepted.iter().any(|effect| matches!(
        effect,
        Effect::HistoryMerge {
            other: 4,
            policy: HistoryMergeChoice::TakeOther,
            ..
        }
    )));
    assert_eq!(hist_ui!(state).busy, Some(HistoryBusy::Merging));
}

#[test]
fn replace_is_blocked_but_save_as_remains_available_when_plan_is_unsafe() {
    let mut state = loaded_state();
    let _ = state.dispatch(Action::HistoryRequestRestore { target: 1 });
    state.dispatch(Action::HistoryRestorePlanReady(Box::new(
        HistoryRestorePlanView {
            plan_token: "token-1".into(),
            target: 1,
            counts: HistoryChangeCounts {
                modified: 1,
                ..HistoryChangeCounts::default()
            },
            unknown_paths: vec!["a.txt — unsupported metadata".into()],
            required_bytes: 100,
            available_bytes: Some(50),
            ..HistoryRestorePlanView::default()
        },
    )));
    let plan = hist_ui!(state).restore_plan.clone().unwrap_or_default();
    assert!(!plan.can_replace());
    let confirm = state.dispatch(Action::HistoryConfirmRestore);
    assert!(confirm
        .iter()
        .all(|effect| !matches!(effect, Effect::HistoryRestore { .. })));
    assert_eq!(hist_ui!(state).busy, None);
    let save = state.dispatch(Action::HistorySaveAs);
    assert!(save
        .iter()
        .any(|effect| matches!(effect, Effect::HistorySaveAs { target: 1 })));
    assert_eq!(hist_ui!(state).busy, Some(HistoryBusy::SavingCopy));
}

#[test]
fn recovery_view_offers_retry_save_and_explicit_accept_actions() {
    let mut state = loaded_state();
    let loaded = state.dispatch(Action::HistoryRecoveryViewLoaded(Box::new(
        HistoryRecoveryView {
            transaction_id: "txn-1".into(),
            kind: "restore".into(),
            phase: "recovery_required".into(),
            backup_dir: "D:/history/recovery/txn-1/backup".into(),
            changes: vec![HistoryDiffRow {
                kind: Some(HistoryDiffKind::Modified),
                path: "a.txt".into(),
                ..HistoryDiffRow::default()
            }],
            ambiguous: vec!["a.txt has newer data".into()],
            ..HistoryRecoveryView::default()
        },
    )));
    assert!(loaded
        .iter()
        .any(|effect| matches!(effect, Effect::InvalidateUi)));
    assert!(hist_ui!(state).recovery.is_some());
    let retry = state.dispatch(Action::HistoryRecoveryRetry);
    assert!(retry
        .iter()
        .any(|effect| matches!(effect, Effect::HistoryRetryRecovery)));
    assert_eq!(hist_ui!(state).busy, Some(HistoryBusy::Recovering));
    let _ = state.dispatch(Action::HistoryOperationFinished {
        level: ToastLevel::Warning,
        message: "still ambiguous".into(),
    });
    let accept = state.dispatch(Action::HistoryRecoveryAccept);
    assert!(accept
        .iter()
        .any(|effect| matches!(effect, Effect::HistoryAcceptRecovery)));
    let _ = state.dispatch(Action::HistoryOperationFinished {
        level: ToastLevel::Success,
        message: "accepted".into(),
    });
    let export = state.dispatch(Action::HistoryRecoveryExport);
    assert!(export
        .iter()
        .any(|effect| matches!(effect, Effect::HistoryExportRecovery)));
}

#[test]
fn single_file_restore_request_emits_path_plan_and_confirms_with_its_token() {
    let mut state = loaded_state();
    let effects = state.dispatch(Action::HistoryRequestRestorePath {
        target: 1,
        path: "report.txt".into(),
    });
    assert!(effects.iter().any(|effect| matches!(
        effect,
        Effect::HistoryPlanRestorePath { target: 1, path } if path == "report.txt"
    )));
    assert_eq!(hist_ui!(state).busy, Some(HistoryBusy::PlanningRestore));
    let _ = state.dispatch(Action::HistoryRestorePlanReady(Box::new(
        HistoryRestorePlanView {
            plan_token: "single-file-token".into(),
            selected_paths: vec!["report.txt".into()],
            target: 1,
            counts: HistoryChangeCounts {
                modified: 1,
                ..HistoryChangeCounts::default()
            },
            rows: vec![HistoryDiffRow {
                kind: Some(HistoryDiffKind::Modified),
                path: "report.txt".into(),
                ..HistoryDiffRow::default()
            }],
            required_bytes: 6,
            available_bytes: Some(10_000),
            ..HistoryRestorePlanView::default()
        },
    )));
    let plan = hist_ui!(state).restore_plan.clone().unwrap_or_default();
    assert_eq!(plan.selected_paths, vec!["report.txt".to_string()]);
    assert!(plan.can_replace());
    let confirm = state.dispatch(Action::HistoryConfirmRestore);
    assert!(confirm.iter().any(|effect| matches!(
        effect,
        Effect::HistoryRestore { target: 1, plan_token } if plan_token == "single-file-token"
    )));
    assert_eq!(hist_ui!(state).busy, Some(HistoryBusy::Restoring));
}

#[test]
fn pin_toggle_updates_note_in_place_and_keeps_the_selected_preview() {
    let mut state = loaded_state();
    let _ = state.dispatch(Action::HistorySelectNote(2));
    assert_eq!(hist_ui!(state).selected_note, Some(2));
    let effects = state.dispatch(Action::HistoryTogglePin { snapshot_id: 2 });
    assert!(effects.iter().any(|effect| matches!(
        effect,
        Effect::HistoryTogglePin {
            snapshot_id: 2,
            pinned: true
        }
    )));
    assert_eq!(hist_ui!(state).busy, Some(HistoryBusy::Pinning));
    let _ = state.dispatch(Action::HistoryPinStateUpdated {
        snapshot_id: 2,
        pinned: true,
    });
    let ui = hist_ui!(state);
    assert!(ui.busy.is_none());
    assert_eq!(ui.selected_note, Some(2));
    assert_eq!(ui.note(2).map(|note| note.pinned), Some(true));
    let effects = state.dispatch(Action::HistoryTogglePin { snapshot_id: 2 });
    assert!(effects.iter().any(|effect| matches!(
        effect,
        Effect::HistoryTogglePin {
            snapshot_id: 2,
            pinned: false
        }
    )));
    let _ = state.dispatch(Action::HistoryPinStateUpdated {
        snapshot_id: 2,
        pinned: false,
    });
    assert_eq!(hist_ui!(state).note(2).map(|note| note.pinned), Some(false));
    assert_eq!(hist_ui!(state).selected_note, Some(2));
}

#[test]
fn gc_forget_links_toggle_replans_and_confirmation_carries_the_choice() {
    let mut state = loaded_state();
    let effects = state.dispatch(Action::HistoryRequestGc);
    assert!(effects.iter().any(|effect| matches!(
        effect,
        Effect::HistoryPlanGc {
            forget_undo_links: false
        }
    )));
    let _ = state.dispatch(Action::HistoryGcPlanReady(Box::new(HistoryGcPlanView {
        reclaimable_bytes: 0,
        ..HistoryGcPlanView::default()
    })));
    let effects = state.dispatch(Action::HistoryToggleGcForgetLinks);
    assert!(effects.iter().any(|effect| matches!(
        effect,
        Effect::HistoryPlanGc {
            forget_undo_links: true
        }
    )));
    assert_eq!(hist_ui!(state).busy, Some(HistoryBusy::PlanningGc));
    assert!(hist_ui!(state).gc_plan.is_none());
    let _ = state.dispatch(Action::HistoryGcPlanReady(Box::new(HistoryGcPlanView {
        reclaimable_bytes: 4096,
        snapshots: 2,
        trees: 2,
        blobs: 1,
        cleared_undo_links: 1,
        forget_undo_links: true,
    })));
    let effects = state.dispatch(Action::HistoryConfirmGc);
    assert!(effects.iter().any(|effect| matches!(
        effect,
        Effect::HistoryGc {
            forget_undo_links: true
        }
    )));
    assert_eq!(hist_ui!(state).busy, Some(HistoryBusy::Cleaning));
}

#[test]
fn git_probe_is_requested_after_overview_and_updates_only_summary_state() {
    let mut state = loaded_state();
    let effects = state.dispatch(Action::HistoryOverviewLoaded(Box::new(sample_overview())));
    assert!(effects
        .iter()
        .any(|effect| matches!(effect, Effect::HistoryGitProbe)));
    assert!(hist_ui!(state).git_loading);
    assert!(hist_ui!(state).git.is_none());
    let summary = HistoryGitSummary {
        branch: Some("main".into()),
        head_short: "abc12345".into(),
        staged: 2,
        unstaged: 1,
        untracked: 1,
        conflicted: 0,
        recent: vec![HistoryGitCommitView {
            id_short: "abc12345".into(),
            summary: "latest commit".into(),
        }],
    };
    let _ = state.dispatch(Action::HistoryGitProbeFinished {
        summary: Some(Box::new(summary)),
        error: None,
    });
    let ui = hist_ui!(state);
    assert!(!ui.git_loading);
    assert!(ui.git_error.is_none());
    assert_eq!(
        ui.git.as_ref().and_then(|git| git.branch.as_deref()),
        Some("main")
    );
    assert_eq!(ui.git.as_ref().map(|git| git.staged), Some(2));
    let _ = state.dispatch(Action::HistoryGitProbeFinished {
        summary: None,
        error: Some("corrupt probe".into()),
    });
    let ui = hist_ui!(state);
    assert!(ui.git.is_none());
    assert_eq!(ui.git_error.as_deref(), Some("corrupt probe"));
    assert!(!ui.git_loading);
}

#[test]
fn git_actions_dialog_gates_stage_and_unstage_on_counts_and_conflicts() {
    let mut state = loaded_state();
    let summary = HistoryGitSummary {
        branch: Some("main".into()),
        head_short: "abc12345".into(),
        staged: 2,
        unstaged: 1,
        untracked: 1,
        conflicted: 0,
        recent: Vec::new(),
    };
    let _ = state.dispatch(Action::HistoryGitProbeFinished {
        summary: Some(Box::new(summary)),
        error: None,
    });
    assert!(!hist_ui!(state).git_write_dialog);
    assert!(!state
        .dispatch(Action::HistoryGitStageAll)
        .iter()
        .any(|effect| matches!(effect, Effect::HistoryGitStageAll)));
    let _ = state.dispatch(Action::HistoryOpenGitActions);
    assert!(hist_ui!(state).git_write_dialog);
    let effects = state.dispatch(Action::HistoryGitStageAll);
    assert!(effects
        .iter()
        .any(|effect| matches!(effect, Effect::HistoryGitStageAll)));
    assert_eq!(hist_ui!(state).busy, Some(HistoryBusy::GitWriting));
    let _ = state.dispatch(Action::HistoryOperationFinished {
        level: ToastLevel::Success,
        message: "Git changes staged".into(),
    });
    assert!(!hist_ui!(state).git_write_dialog);
    assert!(hist_ui!(state).busy.is_none());
    let _ = state.dispatch(Action::HistoryOpenGitActions);
    let _ = state.dispatch(Action::HistoryCancelDialog);
    assert!(!hist_ui!(state).git_write_dialog);
    assert!(hist_ui!(state).busy.is_none());
    let _ = state.dispatch(Action::HistoryOpenGitActions);
    let effects = state.dispatch(Action::HistoryGitUnstageAll);
    assert!(effects
        .iter()
        .any(|effect| matches!(effect, Effect::HistoryGitUnstageAll)));
    assert_eq!(hist_ui!(state).busy, Some(HistoryBusy::GitWriting));
    let _ = state.dispatch(Action::HistoryOperationFinished {
        level: ToastLevel::Success,
        message: "Git staged changes unstaged".into(),
    });
    assert!(!hist_ui!(state).git_write_dialog);
    assert!(hist_ui!(state).busy.is_none());
}

#[test]
fn tutorial_runs_all_five_steps_with_back_reset_exit_and_no_history_effects() {
    let (mut state, _) = AppState::new(
        VfsPath::from_raw("D:/Photos"),
        VfsPath::volumes_root(),
        None,
    );
    let effects = state.dispatch(Action::HistoryTutorialStart);
    assert!(effects
        .iter()
        .all(|effect| matches!(effect, Effect::InvalidateUi)));
    let ui = hist_ui!(state);
    assert!(ui.overview.is_none());
    assert_eq!(ui.tutorial.as_ref().map(|t| t.step.index()), Some(0));
    for expected in 1..=4 {
        let effects = state.dispatch(Action::HistoryTutorialAdvance);
        assert!(effects
            .iter()
            .all(|effect| matches!(effect, Effect::InvalidateUi)));
        assert_eq!(
            hist_ui!(state).tutorial.as_ref().map(|t| t.step.index()),
            Some(expected)
        );
    }
    let _ = state.dispatch(Action::HistoryTutorialAdvance);
    let ui = hist_ui!(state);
    assert!(ui.tutorial.as_ref().is_some_and(|t| t.completed));
    assert_eq!(ui.tutorial.as_ref().and_then(|t| t.result_step), Some(4));
    let _ = state.dispatch(Action::HistoryTutorialBack);
    let ui = hist_ui!(state);
    assert!(!ui.tutorial.as_ref().is_some_and(|t| t.completed));
    assert_eq!(ui.tutorial.as_ref().map(|t| t.step.index()), Some(4));
    let _ = state.dispatch(Action::HistoryTutorialReset);
    assert_eq!(
        hist_ui!(state).tutorial.as_ref().map(|t| t.step.index()),
        Some(0)
    );
    let _ = state.dispatch(Action::HistoryTutorialExit);
    assert!(
        state.history.is_none(),
        "virtual tutorial closes without leaving an empty history sheet"
    );
}

#[test]
fn return_to_now_selects_current_note_and_requests_its_preview() {
    let mut state = loaded_state();
    let _ = state.dispatch(Action::HistorySelectNote(1));
    assert_eq!(hist_ui!(state).selected_note, Some(1));
    let effects = state.dispatch(Action::HistoryReturnToNow);
    assert!(effects.iter().any(|effect| matches!(
        effect,
        Effect::HistoryLoadPreview {
            snapshot_id: 3,
            folder,
            ..
        } if folder.is_empty()
    )));
    assert_eq!(hist_ui!(state).selected_note, Some(3));
    assert!(hist_ui!(state).preview_loading);
}

#[test]
fn tutorial_preserves_the_active_history_view() {
    let mut state = loaded_state();
    let original = hist_ui!(state).mode;
    let _ = state.dispatch(Action::HistoryTutorialStart);
    let _ = state.dispatch(Action::HistoryTutorialExit);
    assert_eq!(hist_ui!(state).mode, original);
}
