//! The stored-theme service's tests. Every scenario takes a [`Harness`] and runs against
//! the embedded store, and, with the `remote-store-tests` feature (which CI's
//! remote-conformance job enables), against a remote store on a real `rhypedb-server`.

mod active;
mod audit;
mod bases;
mod blobs;
mod conflict_sides;
mod delete;
mod deploy;
mod diff;
mod draft;
mod export;
mod fixtures;
mod folders;
mod fork;
mod held;
mod import;
mod interleave;
mod interpose;
mod limits;
mod lineage;
mod markers;
mod newer_deploy;
mod publish;
mod race;
mod rebasing;
mod resolutions;
mod revert;
mod units;

pub(in crate::themes) use fixtures::*;

/// One test per scenario and store: `embedded::<case>` always, `remote::<case>` with the
/// feature on.
macro_rules! scenarios {
    ($($module:ident :: $case:ident),* $(,)?) => {
        mod embedded {
            $(
                #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
                async fn $case() {
                    let h = super::Harness::embedded().await;
                    super::$module::$case(&h).await;
                }
            )*
        }
        #[cfg(feature = "remote-store-tests")]
        mod remote {
            $(
                #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
                async fn $case() {
                    let h = super::Harness::remote().await;
                    super::$module::$case(&h).await;
                }
            )*
        }
    };
}

scenarios!(
    deploy::first_boot_records_r1_and_its_base,
    deploy::instances_racing_on_a_first_boot_and_a_new_base_do_the_work_once,
    deploy::an_unedited_theme_follows_its_files,
    deploy::a_clean_edited_theme_merges_through_the_gate,
    deploy::a_conflict_waits_and_live_keeps_serving,
    deploy::a_file_going_back_to_an_older_version_waits,
    deploy::the_build_stamp_orders_bases,
    deploy::stamped_bases_bring_older_versions_back_without_waiting,
    deploy::an_older_image_restarting_changes_nothing,
    deploy::missing_snapshot_bytes_are_repaired_at_boot,
    deploy::an_exported_change_comes_home_and_dissolves,
    deploy::a_folder_shadowing_a_store_owned_theme_is_skipped,
    conflict_sides::every_side_of_a_conflict_comes_with_its_bytes,
    conflict_sides::a_side_that_lacks_the_file_is_absent,
    conflict_sides::a_text_conflict_comes_with_a_proposed_merge,
    conflict_sides::a_binary_conflict_has_no_proposal,
    limits::a_draft_rebase_past_the_page_template_limit_is_refused,
    limits::an_edits_only_revert_past_the_page_template_limit_is_refused,
    limits::a_clean_deploy_merge_past_the_page_template_limit_holds,
    rebasing::a_held_rebase_resolved_in_the_draft_publishes_onto_the_files,
    rebasing::the_drafts_own_changes_join_the_rebase,
    rebasing::writing_a_conflicted_file_resolves_it,
    rebasing::choosing_these_files_changes_nothing_shared_until_publish,
    rebasing::a_gate_failure_holds_a_clean_merge_with_its_errors,
    rebasing::status_reports_what_this_instance_has,
    rebasing::a_second_rebase_measures_the_draft_from_where_it_sits,
    rebasing::leaving_a_choice_of_files_drops_their_versions,
    rebasing::a_conflict_the_files_no_longer_raise_is_dropped,
    rebasing::a_hold_the_gate_alone_caused_publishes_once_the_gate_passes,
    rebasing::an_unresolved_conflict_stands_when_its_files_go_live,
    rebasing::a_conflict_whose_files_go_back_keeps_the_drafts_edit,
    held::a_reverts_held_conflict_survives_an_unrelated_deploy,
    held::a_reverts_held_conflict_follows_a_deploy_that_moves_it,
    held::changing_a_choice_back_to_ours_restores_the_drafts_own_edit,
    held::an_edit_of_a_conflict_is_not_a_choice_in_the_revision,
    held::discarding_a_draft_drops_the_sides_it_kept,
    newer_deploy::a_newer_deploys_conflict_shows_over_an_older_resolution,
    newer_deploy::a_newer_deploy_asking_the_same_question_keeps_the_answer,
    newer_deploy::a_deploy_passed_over_by_a_chosen_base_keeps_the_choice_shown,
    newer_deploy::a_deploys_conflict_with_the_drafts_own_edit_shows_before_the_rebase,
    newer_deploy::a_choice_against_the_drafts_own_edit_gives_way_to_a_newer_deploy,
    markers::a_write_with_the_conflicts_markers_is_refused,
    markers::marker_lines_a_side_has_of_its_own_are_written,
    resolutions::a_file_taken_from_the_files_still_waits_when_it_goes_back,
    resolutions::a_choice_lasts_while_the_file_holds_it,
    resolutions::writing_a_chosen_file_ends_the_choice,
    import::an_archive_becomes_a_store_owned_theme_with_an_import_r1,
    import::an_import_must_take_a_free_id,
    import::an_import_refuses_an_id_still_holding_theme_options,
    import::an_import_goes_through_the_whole_gate,
    import::a_hostile_archive_stores_nothing,
    import::a_whole_theme_zip_imports_back_to_the_same_tree,
    import::a_changes_zip_holds_the_changed_files_and_lists_deletions,
    lineage::a_lineage_starts_at_r1_with_every_file_added,
    lineage::a_second_lineage_for_the_same_theme_is_a_conflict,
    lineage::reads_answer_for_every_tree_and_refuse_what_is_missing,
    lineage::the_timeline_pages_newest_first_and_filters_by_source,
    lineage::a_deleted_theme_refuses_writes_but_keeps_its_history,
    draft::the_first_write_starts_a_draft_from_live,
    draft::a_stale_draft_version_is_refused_everywhere,
    draft::a_second_draft_cannot_be_started,
    draft::writes_past_the_limits_are_refused_and_change_nothing,
    draft::a_draft_keeps_binary_files_it_does_not_touch,
    draft::images_and_fonts_are_stored_as_blobs_and_published,
    draft::discarding_a_draft_drops_its_references,
    publish::publish_records_the_revision_and_its_lineage,
    publish::an_mcp_publish_names_its_token,
    publish::publishing_an_identical_tree_is_refused_and_keeps_the_draft,
    publish::the_real_gate_refuses_a_broken_template_with_its_line,
    publish::a_clean_edit_publishes_through_the_real_gate_with_its_warnings,
    publish::the_gate_compares_the_draft_with_live,
    publish::publish_is_refused_when_live_or_the_base_moved,
    publish::a_draft_with_conflicts_cannot_publish,
    publish::a_draft_holding_a_revert_publishes_a_revert,
    publish::a_chosen_older_base_becomes_the_newest,
    publish::missing_bytes_refuse_publish_naming_the_file,
    race::two_publishes_racing_get_r37_and_a_conflict,
    race::two_revision_commits_racing_leave_no_gap_and_no_duplicate,
    race::two_draft_starts_racing_get_one_draft,
    race::drafts_sharing_a_new_blob_both_land,
    blobs::identical_bytes_are_one_blob_stored_once,
    blobs::reference_counts_follow_drafts_and_revisions,
    blobs::a_writer_waits_out_a_sweep_and_recreates_the_row,
    audit::every_change_is_audited_and_publish_ties_its_draft,
    audit::a_refused_change_writes_no_audit_row,
    audit::a_first_write_that_never_landed_leaves_no_draft,
    interleave::a_publish_whose_state_moved_before_commit_is_refused,
    interleave::a_publish_whose_draft_moved_before_commit_is_refused,
    interleave::a_write_whose_draft_moved_before_commit_is_refused,
    interleave::a_discard_whose_draft_moved_before_commit_is_refused,
    interleave::a_reference_count_that_moved_before_commit_is_recounted,
    interleave::taking_over_an_opened_row_that_was_brought_up_to_date_rereads_it,
    revert::revert_to_r32_from_r36_publishes_r37,
    revert::a_revert_with_a_message_keeps_it,
    revert::reverting_to_what_is_live_is_refused,
    revert::a_revert_goes_through_the_gate,
    revert::a_revert_leaves_an_open_draft_alone,
    revert::a_revert_across_bases_refuses_without_a_mode,
    revert::a_pending_deploy_also_needs_a_mode,
    revert::a_conflicted_revert_equal_to_live_goes_into_the_draft,
    revert::edits_only_keeps_the_deploys_files,
    revert::edits_only_conflicts_go_into_the_draft,
    revert::exact_brings_back_the_older_files_and_makes_their_base_newest,
    revert::an_exact_revert_waits_as_older_on_the_newer_image,
    revert::an_exact_revert_into_the_draft_publishes_onto_its_base,
    diff::a_diff_lists_added_removed_and_changed_files,
    diff::a_diff_reaches_the_draft_and_the_base,
    diff::a_file_reads_as_of_any_revision,
    diff::reset_puts_the_bases_files_into_the_draft,
    diff::reset_refuses_what_it_cannot_do,
    diff::a_store_owned_theme_has_no_base_to_reset_to,
    export::a_patch_applies_onto_the_base_folder_and_hashes_to_live,
    export::into_a_folder_at_the_base_writes_live_and_the_change_dissolves,
    export::into_a_folder_off_the_base_writes_nothing,
    export::a_store_owned_theme_exports_whole_with_its_binaries,
    export::a_binary_change_applies_onto_the_base_with_git,
    export::the_draft_and_a_revision_export_against_their_bases,
    fork::forking_the_built_in_starts_a_store_owned_lineage,
    fork::forking_a_file_theme_at_an_old_revision_copies_that_revision,
    fork::a_fork_edits_and_publishes_with_no_base,
    fork::lineage_follows_forks_up_and_down,
    fork::a_fork_diffs_against_its_source,
    fork::a_fork_that_cannot_take_its_id_writes_nothing,
    fork::two_forks_racing_for_one_id_make_one_theme,
    delete::a_deleted_theme_keeps_its_history_and_restores_whole,
    delete::delete_refuses_what_it_must_not_hide,
    delete::forks_of_a_deleted_theme_are_left_alone,
    delete::a_delete_racing_a_publish_loses_its_guard,
    active::a_delete_loses_to_a_save_that_makes_the_theme_active,
    active::a_save_loses_to_a_delete_of_its_theme,
    active::a_save_of_a_theme_with_no_lineage_loses_to_its_delete,
    active::a_delete_writes_nothing_to_the_sites_theme,
    active::a_corrupt_theme_setting_stops_no_delete,
    active::a_delete_commits_beside_a_save_of_another_theme,
);
