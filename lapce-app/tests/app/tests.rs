use std::time::Duration;

use lapce_core::process::Start as _;
use lapce_rpc::terminal::TermId;
use serde_json::json;

use crate::{
    Test, brackets, branches_panel, breakpoints, caret, commit_box, diff,
    driver::{
        CountingListener, Fixture, Lapce, bounds, count_nodes, find_node, has_node,
        logged, node_id, nodes, subtree,
    },
    edit_menu, extension_search, first_line, line_errors, review, review_panel,
    settings_list, terminal, unsaved_diff, wrapped,
};

pub const ALL: &[Test] = &[
    Test::headless_only(
        "a_terminal_goes_on_where_its_panel_is_moved_to",
        terminal::a_terminal_goes_on_where_its_panel_is_moved_to,
    ),
    Test::headless_only(
        "two_split_terminals_go_on_where_their_panel_is_moved_to",
        terminal::two_split_terminals_go_on_where_their_panel_is_moved_to,
    ),
    Test::headless_only(
        "a_run_and_a_debug_go_on_where_the_terminal_panel_is_moved_to",
        terminal::a_run_and_a_debug_go_on_where_the_terminal_panel_is_moved_to,
    ),
    Test::headless_only(
        "a_closed_terminal_ends_its_state_and_its_shell",
        terminal::a_closed_terminal_ends_its_state_and_its_shell,
    ),
    Test::headless_only(
        "a_terminal_closed_after_a_move_ends_its_state_and_its_shell",
        terminal::a_terminal_closed_after_a_move_ends_its_state_and_its_shell,
    ),
    Test::headless_only(
        "ctrl_w_in_a_panel_closes_no_file",
        terminal::ctrl_w_in_a_panel_closes_no_file,
    ),
    Test::headless_only(
        "a_key_in_an_empty_terminal_panel_starts_the_default_profile",
        terminal::a_key_in_an_empty_terminal_panel_starts_the_default_profile,
    ),
    Test::headless_only(
        "a_split_terminal_starts_the_default_profile",
        terminal::a_split_terminal_starts_the_default_profile,
    ),
    Test::headless_only(
        "a_closed_debug_terminal_of_a_split_ends_its_session",
        terminal::a_closed_debug_terminal_of_a_split_ends_its_session,
    ),
    Test::headless_only(
        "a_restarted_run_ends_the_state_of_the_one_before",
        terminal::a_restarted_run_ends_the_state_of_the_one_before,
    ),
    Test::headless_only(
        "every_panel_can_be_moved",
        terminal::every_panel_can_be_moved,
    ),
    Test::headless_only(
        "a_plain_text_file_opened_and_edited_never_writes_the_sticky_header_height",
        a_plain_text_file_opened_and_edited_never_writes_the_sticky_header_height,
    ),
    Test::headless_only(
        "a_server_message_cut_inside_a_string_waits_for_its_end",
        a_server_message_cut_inside_a_string_waits_for_its_end,
    ),
    Test::headless_only(
        "a_server_message_cut_inside_a_character_waits_for_its_end",
        a_server_message_cut_inside_a_character_waits_for_its_end,
    ),
    Test::headless_only(
        "a_finished_server_message_that_is_not_json_fails_the_test",
        a_finished_server_message_that_is_not_json_fails_the_test,
    ),
    Test::headless_only(
        "at_ui_scale_1_2_the_window_edges_and_panel_space_fit_the_window",
        at_ui_scale_1_2_the_window_edges_and_panel_space_fit_the_window,
    ),
    Test::headless_only(
        "at_ui_scale_1_the_window_edges_and_panel_space_fit_the_window",
        at_ui_scale_1_the_window_edges_and_panel_space_fit_the_window,
    ),
    Test::headless_only(
        "with_the_custom_titlebar_off_the_drag_areas_stay_hidden_and_the_panel_space_fits_the_window",
        with_the_custom_titlebar_off_the_drag_areas_stay_hidden_and_the_panel_space_fits_the_window,
    ),
    Test::headless_only(
        "a_ui_scale_change_with_no_resize_moves_the_panel_space_to_the_window",
        a_ui_scale_change_with_no_resize_moves_the_panel_space_to_the_window,
    ),
    Test::both(
        "close_all_closes_a_group_whose_last_tab_is_active",
        close_all_closes_a_group_whose_last_tab_is_active,
    ),
    Test::both(
        "closing_the_last_window_by_request_and_starting_again_reopens_the_file",
        closing_the_last_window_by_request_and_starting_again_reopens_the_file,
    ),
    Test::headless_only(
        "a_terminal_that_ends_after_lapce_stopped_does_not_hold_up_the_next_lapce",
        a_terminal_that_ends_after_lapce_stopped_does_not_hold_up_the_next_lapce,
    ),
    Test::headless_only(
        "a_terminal_that_ends_after_its_window_closed_does_not_hold_up_lapce",
        a_terminal_that_ends_after_its_window_closed_does_not_hold_up_lapce,
    ),
    Test::headless_only(
        "the_caret_is_behind_what_is_composed_and_the_input_methods_window_below_it",
        the_caret_is_behind_what_is_composed_and_the_input_methods_window_below_it,
    ),
    Test::headless_only(
        "an_ime_preedit_shows_in_the_find_and_replace_inputs",
        an_ime_preedit_shows_in_the_find_and_replace_inputs,
    ),
    Test::headless_only(
        "ime_text_reaches_the_explorer_naming_box",
        ime_text_reaches_the_explorer_naming_box,
    ),
    Test::both(
        "ime_text_reaches_the_keyboard_shortcuts_search",
        ime_text_reaches_the_keyboard_shortcuts_search,
    ),
    Test::headless_only(
        "an_ime_preedit_shows_in_the_editor_until_committed_or_cleared",
        an_ime_preedit_shows_in_the_editor_until_committed_or_cleared,
    ),
    Test::headless_only(
        "ime_text_reaches_the_palette_input",
        ime_text_reaches_the_palette_input,
    ),
    Test::headless_only(
        "a_line_previewed_in_the_palette_leaves_its_input_method_on",
        a_line_previewed_in_the_palette_leaves_its_input_method_on,
    ),
    Test::headless_only(
        "ime_text_reaches_the_find_input",
        ime_text_reaches_the_find_input,
    ),
    Test::headless_only(
        "enter_and_shift_enter_in_find_move_the_caret_without_selecting",
        enter_and_shift_enter_in_find_move_the_caret_without_selecting,
    ),
    Test::both(
        "ime_text_reaches_the_focused_editor",
        ime_text_reaches_the_focused_editor,
    ),
    Test::both(
        "the_focused_node_follows_lapce_focus_through_the_palette",
        the_focused_node_follows_lapce_focus_through_the_palette,
    ),
    Test::both(
        "the_focused_node_follows_find_open_and_close",
        the_focused_node_follows_find_open_and_close,
    ),
    Test::both(
        "the_focused_node_follows_find_in_the_active_split",
        the_focused_node_follows_find_in_the_active_split,
    ),
    Test::both(
        "the_focused_node_follows_the_split_focus_commands",
        the_focused_node_follows_the_split_focus_commands,
    ),
    Test::both(
        "the_focused_node_follows_each_panel_focus_command",
        the_focused_node_follows_each_panel_focus_command,
    ),
    Test::both(
        "the_focused_node_follows_the_about_popup",
        the_focused_node_follows_the_about_popup,
    ),
    Test::both(
        "the_focused_node_follows_an_alert_shown_and_dismissed",
        the_focused_node_follows_an_alert_shown_and_dismissed,
    ),
    Test::both(
        "the_focused_node_follows_a_diff_editors_side",
        the_focused_node_follows_a_diff_editors_side,
    ),
    Test::both(
        "a_click_on_the_status_bar_leaves_the_editor_focused",
        a_click_on_the_status_bar_leaves_the_editor_focused,
    ),
    Test::both(
        "a_click_into_a_panel_that_takes_focus_focuses_its_target",
        a_click_into_a_panel_that_takes_focus_focuses_its_target,
    ),
    Test::both(
        "a_click_into_the_problem_panel_leaves_the_editor_focused",
        a_click_into_the_problem_panel_leaves_the_editor_focused,
    ),
    Test::both(
        "the_focused_node_follows_a_click_into_the_other_split",
        the_focused_node_follows_a_click_into_the_other_split,
    ),
    Test::both(
        "a_settings_input_keeps_focus_across_a_save",
        a_settings_input_keeps_focus_across_a_save,
    ),
    Test::both(
        "a_settings_dropdown_opens_its_list",
        a_settings_dropdown_opens_its_list,
    ),
    Test::headless_only("a_click_on_the_box_of_an_open_settings_list_closes_it", a_click_on_the_box_of_an_open_settings_list_closes_it),
    Test::headless_only("space_opens_a_list_in_the_settings", space_opens_a_list_in_the_settings),
    Test::headless_only("an_open_settings_list_closes_when_neither_it_nor_its_box_has_the_focus", an_open_settings_list_closes_when_neither_it_nor_its_box_has_the_focus),
    Test::headless_only(
        "the_focused_node_follows_rename_and_code_action",
        the_focused_node_follows_rename_and_code_action,
    ),
    Test::both(
        "a_floem_focus_move_to_the_search_input_makes_search_lapces_focus",
        a_floem_focus_move_to_the_search_input_makes_search_lapces_focus,
    ),
    Test::both(
        "tab_moves_between_settings_controls",
        tab_moves_between_settings_controls,
    ),
    Test::both(
        "tab_and_enter_answer_an_alert",
        tab_and_enter_answer_an_alert,
    ),
    Test::both(
        "the_editor_and_terminal_keep_tab_and_alt_arrows",
        the_editor_and_terminal_keep_tab_and_alt_arrows,
    ),
    Test::both(
        "tab_writes_nothing_in_the_search_input_and_the_naming_box",
        tab_writes_nothing_in_the_search_input_and_the_naming_box,
    ),
    Test::headless_only(
        "popups_keep_tab_inside",
        popups_keep_tab_inside,
    ),
    Test::both(
        "tab_from_settings_never_reaches_the_root_editors_terminals_or_panels",
        tab_from_settings_never_reaches_the_root_editors_terminals_or_panels,
    ),
    Test::headless_only("space_sets_a_checkbox_in_the_settings", space_sets_a_checkbox_in_the_settings),
    Test::headless_only("a_checkbox_in_the_settings_is_as_wide_as_its_words", a_checkbox_in_the_settings_is_as_wide_as_its_words),
    Test::headless_only("a_tab_has_its_close_button_at_the_left", || a_tab_has_its_close_button_at("Left")),
    Test::headless_only("a_tab_has_its_close_button_at_the_right", || a_tab_has_its_close_button_at("Right")),
    Test::headless_only(
        "a_keyboard_focused_checkbox_shows_the_ring_and_a_clicked_one_does_not",
        a_keyboard_focused_checkbox_shows_the_ring_and_a_clicked_one_does_not,
    ),
    Test::both(
        "escaping_the_palette_returns_focus_to_the_terminal",
        escaping_the_palette_returns_focus_to_the_terminal,
    ),
    Test::both(
        "escaping_the_palette_returns_focus_to_a_search_or_settings_input_or_the_editor",
        escaping_the_palette_returns_focus_to_a_search_or_settings_input_or_the_editor,
    ),
    Test::both(
        "palette_commands_that_move_focus_end_where_they_put_it",
        palette_commands_that_move_focus_end_where_they_put_it,
    ),
    Test::headless_only(
        "the_code_action_list_returns_focus_on_escape_and_keeps_a_click_elsewhere",
        the_code_action_list_returns_focus_on_escape_and_keeps_a_click_elsewhere,
    ),
    Test::headless_only(
        "rename_returns_focus_to_its_editor_on_escape_and_enter",
        rename_returns_focus_to_its_editor_on_escape_and_enter,
    ),
    Test::headless_only(
        "accepting_a_palette_command_keeps_its_focus_as_before",
        accepting_a_palette_command_keeps_its_focus_as_before,
    ),
    Test::headless_only(
        "the_about_popup_returns_focus_to_the_terminal_or_leaves_the_workbench",
        the_about_popup_returns_focus_to_the_terminal_or_leaves_the_workbench,
    ),
    Test::both(
        "an_alert_from_the_palette_returns_focus_to_the_editor",
        an_alert_from_the_palette_returns_focus_to_the_editor,
    ),
    Test::headless_only(
        "closing_the_only_editor_from_the_palette_leaves_the_workbench",
        closing_the_only_editor_from_the_palette_leaves_the_workbench,
    ),
    Test::headless_only(
        "a_floem_focus_move_while_the_alert_shows_leaves_lapces_focus",
        a_floem_focus_move_while_the_alert_shows_leaves_lapces_focus,
    ),
    Test::headless_only(
        "a_floem_move_between_settings_inputs_after_an_unfollowed_one_is_followed",
        a_floem_move_between_settings_inputs_after_an_unfollowed_one_is_followed,
    ),
    Test::headless_only(
        "the_pockets_are_the_plain_inputs_and_what_lies_in_no_target",
        the_pockets_are_the_plain_inputs_and_what_lies_in_no_target,
    ),
    Test::both(
        "an_open_settings_list_outside_every_target_keeps_floems_focus",
        an_open_settings_list_outside_every_target_keeps_floems_focus,
    ),
    Test::headless_only(
        "a_wait_judges_no_moment_while_lapce_is_busy",
        a_wait_judges_no_moment_while_lapce_is_busy,
    ),
    Test::headless_only(
        "never_judges_only_settled_moments",
        never_judges_only_settled_moments,
    ),
    Test::both(
        "never_fails_on_a_settled_moment_where_wrong_holds",
        never_fails_on_a_settled_moment_where_wrong_holds,
    ),
    Test::headless_only(
        "an_explorer_rename_from_the_palette_ends_with_focus_in_the_explorer",
        an_explorer_rename_from_the_palette_ends_with_focus_in_the_explorer,
    ),
    Test::headless_only(
        "floem_focus_moved_into_another_editor_tab_makes_it_active",
        floem_focus_moved_into_another_editor_tab_makes_it_active,
    ),
    Test::headless_only(
        "floem_focus_moved_into_a_diff_side_focuses_that_side",
        floem_focus_moved_into_a_diff_side_focuses_that_side,
    ),
    Test::headless_only(
        "a_plugin_off_for_a_workspace_is_off_there_alone_after_a_restart",
        a_plugin_off_for_a_workspace_is_off_there_alone_after_a_restart,
    ),
    Test::headless_only(
        "what_a_server_gave_goes_when_its_plugin_is_turned_off",
        what_a_server_gave_goes_when_its_plugin_is_turned_off,
    ),
    Test::headless_only(
        "what_a_server_gave_goes_when_it_dies",
        what_a_server_gave_goes_when_it_dies,
    ),
    Test::headless_only(
        "what_a_server_gives_comes_back_when_its_plugin_is_reloaded",
        what_a_server_gives_comes_back_when_its_plugin_is_reloaded,
    ),
    Test::headless_only(
        "floem_focus_moved_into_find_or_replace_gives_find_focus",
        floem_focus_moved_into_find_or_replace_gives_find_focus,
    ),
    Test::headless_only(
        "floem_focus_moved_into_a_popup_sets_lapces_focus_to_it",
        floem_focus_moved_into_a_popup_sets_lapces_focus_to_it,
    ),
    Test::headless_only(
        "floem_focus_moved_into_a_panel_sets_lapces_focus_to_it",
        floem_focus_moved_into_a_panel_sets_lapces_focus_to_it,
    ),
    Test::headless_only(
        "floem_focus_moved_into_a_terminal_makes_it_the_active_one",
        floem_focus_moved_into_a_terminal_makes_it_the_active_one,
    ),
    Test::headless_only(
        "a_floem_focus_move_into_the_problem_panel_leaves_lapces_focus",
        a_floem_focus_move_into_the_problem_panel_leaves_lapces_focus,
    ),
    Test::headless_only(
        "a_window_with_nothing_focused_focuses_the_target",
        a_window_with_nothing_focused_focuses_the_target,
    ),
    Test::headless_only(
        "with_nothing_focused_and_lapce_in_the_explorer_a_shortcut_runs_once_and_typing_changes_no_editor",
        with_nothing_focused_and_lapce_in_the_explorer_a_shortcut_runs_once_and_typing_changes_no_editor,
    ),
    Test::headless_only(
        "with_nothing_focused_a_typed_character_goes_once_into_the_editor_lapce_has_focused",
        with_nothing_focused_a_typed_character_goes_once_into_the_editor_lapce_has_focused,
    ),
    Test::both(
        "picking_a_settings_dropdown_item_hands_focus_to_the_settings_tab",
        picking_a_settings_dropdown_item_hands_focus_to_the_settings_tab,
    ),
    Test::headless_only(
        "a_key_that_opens_the_palette_ends_an_explorer_rename",
        a_key_that_opens_the_palette_ends_an_explorer_rename,
    ),
    Test::headless_only(
        "the_targets_keyboard_focus_state_is_as_at_master",
        the_targets_keyboard_focus_state_is_as_at_master,
    ),
    Test::headless_only(
        "a_search_result_is_not_shown_in_the_place_of_another",
        a_search_result_is_not_shown_in_the_place_of_another,
    ),
    Test::headless_only(
        "typing_reaches_the_rename_global_search_and_commit_inputs",
        typing_reaches_the_rename_global_search_and_commit_inputs,
    ),
    Test::both(
        "a_file_opened_by_its_accessibility_click_shows_its_tab",
        a_file_opened_by_its_accessibility_click_shows_its_tab,
    ),
    Test::both(
        "the_explorer_status_bar_and_source_control_show_an_uncommitted_change",
        the_explorer_status_bar_and_source_control_show_an_uncommitted_change,
    ),
    Test::both(
        "a_clean_repository_shows_no_change_mark_and_no_changed_file",
        a_clean_repository_shows_no_change_mark_and_no_changed_file,
    ),
    Test::both(
        "the_server_listens_on_loopback_and_needs_its_token",
        the_server_listens_on_loopback_and_needs_its_token,
    ),
    #[cfg(feature = "automation")]
    Test::window_only(
        "the_token_stays_out_of_the_profile_folder",
        the_token_stays_out_of_the_profile_folder,
    ),
    #[cfg(feature = "automation")]
    Test::window_only(
        "an_automation_lapce_on_a_profile_in_use_opens_its_own_window_and_server",
        an_automation_lapce_on_a_profile_in_use_opens_its_own_window_and_server,
    ),
    #[cfg(feature = "automation")]
    Test::window_only(
        "a_run_writes_only_to_its_profile_folder_and_its_settings_take_effect",
        a_run_writes_only_to_its_profile_folder_and_its_settings_take_effect,
    ),
    Test::both(
        "a_setting_changed_from_the_palette_is_saved_to_the_profile",
        a_setting_changed_from_the_palette_is_saved_to_the_profile,
    ),
    // Without --automation Lapce takes focus, which on the Mac is the user's.
    #[cfg(all(feature = "automation", target_os = "linux"))]
    Test::window_only(
        "the_login_shell_runs_without_automation_and_not_with_it",
        the_login_shell_runs_without_automation_and_not_with_it,
    ),
    // Without --automation Lapce takes focus, which on the Mac is the user's.
    #[cfg(all(feature = "automation", target_os = "linux"))]
    Test::window_only(
        "a_lapce_on_another_profile_opens_its_own_window",
        a_lapce_on_another_profile_opens_its_own_window,
    ),
    Test::both(
        "the_explorer_lists_the_fixtures_files",
        the_explorer_lists_the_fixtures_files,
    ),
    Test::headless_only(
        "a_file_emptied_and_then_written_by_another_program_is_one_change",
        a_file_emptied_and_then_written_by_another_program_is_one_change,
    ),
    Test::headless_only(
        "a_file_opened_from_the_explorer_shows_after_one_settle",
        a_file_opened_from_the_explorer_shows_after_one_settle,
    ),
    Test::headless_only(
        "a_letter_typed_before_the_text_is_there_is_dropped",
        a_letter_typed_before_the_text_is_there_is_dropped,
    ),
    Test::headless_only(
        "edit_commands_before_the_text_is_there_do_nothing",
        edit_commands_before_the_text_is_there_do_nothing,
    ),
    Test::headless_only(
        "other_edits_before_the_text_is_there_do_nothing",
        other_edits_before_the_text_is_there_do_nothing,
    ),
    Test::headless_only(
        "vims_line_commands_before_the_text_is_there_do_nothing",
        vims_line_commands_before_the_text_is_there_do_nothing,
    ),
    Test::headless_only(
        "vims_line_commands_leave_a_read_only_file_as_it_is",
        vims_line_commands_leave_a_read_only_file_as_it_is,
    ),
    Test::headless_only(
        "an_indent_in_vim_leaves_the_caret_on_its_letter",
        an_indent_in_vim_leaves_the_caret_on_its_letter,
    ),
    Test::headless_only(
        "an_edit_lapce_makes_itself_waits_for_the_text",
        an_edit_lapce_makes_itself_waits_for_the_text,
    ),
    Test::headless_only("a_settle_that_fails_names_what_is_pending_and_for_how_long", a_settle_that_fails_names_what_is_pending_and_for_how_long),
    Test::headless_only("a_settle_without_a_window_names_no_time", a_settle_without_a_window_names_no_time),
    Test::headless_only(
        "a_proxy_request_is_pending_until_its_response_handler_has_run",
        a_proxy_request_is_pending_until_its_response_handler_has_run,
    ),
    Test::both(
        "new_window_opens_a_second_window",
        new_window_opens_a_second_window,
    ),
    Test::both(
        "closing_a_confirmed_editor_tab_raises_no_diagnostic",
        closing_a_confirmed_editor_tab_raises_no_diagnostic,
    ),
    Test::both(
        "closing_one_of_two_splits_of_a_file_raises_no_diagnostic",
        closing_one_of_two_splits_of_a_file_raises_no_diagnostic,
    ),
    Test::both(
        "open_editors_follows_after_a_nested_split_has_closed",
        open_editors_follows_after_a_nested_split_has_closed,
    ),
    Test::both(
        "closing_an_untitled_file_raises_no_diagnostic",
        closing_an_untitled_file_raises_no_diagnostic,
    ),
    Test::both(
        "closing_a_diff_editor_tab_raises_no_diagnostic",
        closing_a_diff_editor_tab_raises_no_diagnostic,
    ),
    Test::headless_only(
        "splitting_a_confirmed_tab_gives_a_confirmed_tab",
        splitting_a_confirmed_tab_gives_a_confirmed_tab,
    ),
    Test::both(
        "opening_a_file_over_a_preview_tab_raises_no_diagnostic",
        opening_a_file_over_a_preview_tab_raises_no_diagnostic,
    ),
    Test::both(
        "keyboard_shortcuts_taking_a_listed_preview_tab_raises_no_diagnostic",
        keyboard_shortcuts_taking_a_listed_preview_tab_raises_no_diagnostic,
    ),
    Test::both(
        "closing_an_edited_file_after_it_replaced_a_diff_preview_asks_to_save",
        closing_an_edited_file_after_it_replaced_a_diff_preview_asks_to_save,
    ),
    #[cfg(feature = "automation")]
    Test::window_only(
        "quitting_with_no_editor_open_exits_cleanly",
        quitting_with_no_editor_open_exits_cleanly,
    ),
    #[cfg(feature = "automation")]
    Test::window_only(
        "quitting_with_two_files_in_a_vertical_split_exits_cleanly",
        quitting_with_two_files_in_a_vertical_split_exits_cleanly,
    ),
    #[cfg(feature = "automation")]
    Test::window_only(
        "quitting_and_starting_again_restores_two_files_in_a_split",
        quitting_and_starting_again_restores_two_files_in_a_split,
    ),
    Test::both(
        "closing_a_window_tab_raises_no_diagnostic_and_leaves_the_other_working",
        closing_a_window_tab_raises_no_diagnostic_and_leaves_the_other_working,
    ),
    Test::both(
        "reloading_the_window_raises_no_diagnostic",
        reloading_the_window_raises_no_diagnostic,
    ),
    Test::headless_only(
        "opening_another_folder_in_the_window_tab_raises_no_diagnostic",
        opening_another_folder_in_the_window_tab_raises_no_diagnostic,
    ),
    #[cfg(feature = "automation")]
    Test::window_only(
        "closing_one_of_two_windows_raises_no_diagnostic_and_leaves_the_other_working",
        closing_one_of_two_windows_raises_no_diagnostic_and_leaves_the_other_working,
    ),
    Test::headless_only(
        "a_closed_window_tab_ends_its_main_split_and_panels",
        a_closed_window_tab_ends_its_main_split_and_panels,
    ),
    Test::headless_only(
        "a_closed_editor_and_its_editor_tab_end_and_the_file_document_stays",
        a_closed_editor_and_its_editor_tab_end_and_the_file_document_stays,
    ),
    Test::headless_only(
        "a_closed_restored_editor_ends",
        a_closed_restored_editor_ends,
    ),
    Test::headless_only("a_closed_split_editor_ends", a_closed_split_editor_ends),
    Test::headless_only(
        "a_closed_untitled_file_and_its_document_end",
        a_closed_untitled_file_and_its_document_end,
    ),
    Test::headless_only("a_closed_diff_editor_ends", a_closed_diff_editor_ends),
    Test::both(
        "a_diagnostic_lapce_raises_fails_the_test_unless_expected",
        a_diagnostic_lapce_raises_fails_the_test_unless_expected,
    ),
    Test::inner(
        "inner_a_raised_diagnostic_not_expected",
        inner_a_raised_diagnostic_not_expected,
    ),
    Test::both(
        "a_raised_diagnostic_expected_passes",
        a_raised_diagnostic_expected_passes,
    ),
    // The process-tree check lists processes with ps; on Windows only the test process is killed.
    #[cfg(unix)]
    Test::headless_only(
        "a_test_that_never_settles_fails_at_its_bound_and_leaves_no_process",
        a_test_that_never_settles_fails_at_its_bound_and_leaves_no_process,
    ),
    #[cfg(unix)]
    Test::inner(
        "inner_holding_pending_work_forever",
        inner_holding_pending_work_forever,
    ),
    Test::both(
        "with_plugins_disabled_a_matching_plugin_is_not_activated",
        with_plugins_disabled_a_matching_plugin_is_not_activated,
    ),
    Test::both(
        "without_the_flags_a_matching_plugin_is_activated",
        without_the_flags_a_matching_plugin_is_activated,
    ),
    Test::both(
        "a_plugins_calls_are_not_in_the_log",
        a_plugins_calls_are_not_in_the_log,
    ),
    Test::both(
        "two_tests_in_parallel_each_see_their_own_settings",
        two_tests_in_parallel_each_see_their_own_settings,
    ),
    Test::inner("inner_modal_on", inner_modal_on),
    Test::inner("inner_modal_off", inner_modal_off),
    #[cfg(unix)]
    Test::both(
        "a_test_passes_with_home_empty_and_unwritable",
        a_test_passes_with_home_empty_and_unwritable,
    ),
    Test::both(
        "a_test_writes_nothing_to_home",
        a_test_writes_nothing_to_home,
    ),
    Test::inner("inner_opens_a_file", inner_opens_a_file),
    Test::inner(
        "inner_fails_with_a_file_open",
        inner_fails_with_a_file_open,
    ),
    Test::headless_only(
        "a_test_leaves_no_folder_behind_whether_it_passes_or_fails",
        a_test_leaves_no_folder_behind_whether_it_passes_or_fails,
    ),
    Test::headless_only(
        "stopping_lapce_saves_its_open_window",
        stopping_lapce_saves_its_open_window,
    ),
    Test::headless_only(
        "stopping_lapce_waits_for_the_saves_already_queued",
        stopping_lapce_waits_for_the_saves_already_queued,
    ),
    Test::both(
        "a_git_fixture_shows_its_branch_and_that_it_has_changes",
        a_git_fixture_shows_its_branch_and_that_it_has_changes,
    ),
    Test::both(
        "a_workspace_without_git_shows_no_branch",
        a_workspace_without_git_shows_no_branch,
    ),
    Test::both(
        "with_the_flags_lapce_makes_no_connection_to_the_proxy",
        with_the_flags_lapce_makes_no_connection_to_the_proxy,
    ),
    Test::both(
        "without_the_flags_lapce_reaches_the_proxy",
        without_the_flags_lapce_reaches_the_proxy,
    ),
    #[cfg(feature = "automation")]
    Test::window_only(
        "quitting_and_starting_again_reopens_the_file",
        quitting_and_starting_again_reopens_the_file,
    ),
    #[cfg(all(feature = "automation", not(target_os = "macos")))]
    Test::window_only(
        "closing_the_last_window_and_starting_again_reopens_the_file",
        closing_the_last_window_and_starting_again_reopens_the_file,
    ),
    Test::both(
        "editor_tabs_are_named_selected_and_marked_preview_and_modified",
        editor_tabs_are_named_selected_and_marked_preview_and_modified,
    ),
    Test::both(
        "the_explorer_is_a_tree_of_named_rows_with_expansion_and_git_status",
        the_explorer_is_a_tree_of_named_rows_with_expansion_and_git_status,
    ),
    Test::headless_only(
        "the_explorer_naming_box_is_named_for_what_it_does",
        the_explorer_naming_box_is_named_for_what_it_does,
    ),
    Test::both(
        "the_palette_input_and_rows_are_named_and_the_selected_row_moves",
        the_palette_input_and_rows_are_named_and_the_selected_row_moves,
    ),
    Test::headless_only("a_shortcut_is_recorded_and_saved_by_the_keyboard", crate::typed_shortcut::a_shortcut_is_recorded_and_saved_by_the_keyboard),
    Test::headless_only("an_escape_before_another_key_is_recorded", crate::typed_shortcut::an_escape_before_another_key_is_recorded),
    Test::headless_only("a_shift_escape_is_recorded_and_ends_nothing", crate::typed_shortcut::a_shift_escape_is_recorded_and_ends_nothing),
    Test::headless_only("a_recorded_shortcut_is_given_up_by_the_keyboard", crate::typed_shortcut::a_recorded_shortcut_is_given_up_by_the_keyboard),
    Test::headless_only("tab_stays_in_the_box_of_a_shortcut", crate::typed_shortcut::tab_stays_in_the_box_of_a_shortcut),
    Test::headless_only("nothing_recorded_leads_to_cancel", crate::typed_shortcut::nothing_recorded_leads_to_cancel),
    Test::both(
        "the_keyboard_shortcuts_rows_are_named_and_hold_their_key_labels",
        the_keyboard_shortcuts_rows_are_named_and_hold_their_key_labels,
    ),
    Test::both(
        "the_status_bar_branch_is_a_button_with_the_change_mark",
        the_status_bar_branch_is_a_button_with_the_change_mark,
    ),
    Test::both(
        "a_tab_takes_an_accessibility_click_after_a_right_click",
        a_tab_takes_an_accessibility_click_after_a_right_click,
    ),
    Test::both(
        "a_right_click_on_the_status_bar_branch_lists_the_branches",
        a_right_click_on_the_status_bar_branch_lists_the_branches,
    ),
    Test::headless_only(
        "the_status_bar_counts_errors_and_warnings",
        the_status_bar_counts_errors_and_warnings,
    ),
    Test::both(
        "source_control_files_are_named_with_status_and_their_checkbox_toggles",
        source_control_files_are_named_with_status_and_their_checkbox_toggles,
    ),
    Test::both(
        "the_panel_switcher_button_shows_its_panel_and_is_selected",
        the_panel_switcher_button_shows_its_panel_and_is_selected,
    ),
    Test::both(
        "the_editor_value_is_the_documents_text",
        the_editor_value_is_the_documents_text,
    ),
    Test::headless_only(
        "each_state_reaches_the_semantics_stream_without_a_frame",
        each_state_reaches_the_semantics_stream_without_a_frame,
    ),
    Test::both(
        "a_middle_click_on_a_tab_closes_it_and_keeps_the_selected_tab",
        a_middle_click_on_a_tab_closes_it_and_keeps_the_selected_tab,
    ),
    Test::both(
        "a_forward_button_bound_in_a_keymap_runs_its_command",
        a_forward_button_bound_in_a_keymap_runs_its_command,
    ),
    Test::both(
        "ctrl_and_the_middle_button_bound_in_a_keymap_runs_its_command_only_with_ctrl",
        ctrl_and_the_middle_button_bound_in_a_keymap_runs_its_command_only_with_ctrl,
    ),
    Test::both(
        "a_tab_pressed_and_released_as_two_inputs_is_selected",
        a_tab_pressed_and_released_as_two_inputs_is_selected,
    ),
    Test::both(
        "command_shift_7_on_a_german_layout_toggles_a_line_comment",
        command_shift_7_on_a_german_layout_toggles_a_line_comment,
    ),
    Test::headless_only("a_line_comment_has_its_end_in_a_language_where_it_needs_one", crate::line_comment::a_line_comment_has_its_end_in_a_language_where_it_needs_one),
    Test::both(
        "typing_counts_work_and_a_second_read_counts_none",
        typing_counts_work_and_a_second_read_counts_none,
    ),
    Test::both(
        "a_file_changed_and_saved_shows_as_changed_in_the_explorer_status_bar_and_source_control",
        a_file_changed_and_saved_shows_as_changed_in_the_explorer_status_bar_and_source_control,
    ),
    Test::headless_only(
        "a_letter_after_another_program_made_the_file_shorter_goes_to_its_end",
        a_letter_after_another_program_made_the_file_shorter_goes_to_its_end,
    ),
    Test::headless_only(
        "enter_after_another_program_made_the_file_shorter_adds_a_line_at_its_end",
        enter_after_another_program_made_the_file_shorter_adds_a_line_at_its_end,
    ),
    Test::headless_only(
        "selections_move_with_the_text_another_program_changed",
        selections_move_with_the_text_another_program_changed,
    ),
    Test::headless_only(
        "a_caret_in_what_another_program_changed_stays_between_two_characters",
        a_caret_in_what_another_program_changed_stays_between_two_characters,
    ),
    Test::headless_only(
        "every_editor_on_a_file_keeps_its_caret_within_the_text",
        every_editor_on_a_file_keeps_its_caret_within_the_text,
    ),
    Test::headless_only(
        "a_caret_where_another_split_types_goes_behind_the_text",
        a_caret_where_another_split_types_goes_behind_the_text,
    ),
    Test::headless_only(
        "a_caret_in_unsaved_text_is_there_again_after_a_restart",
        a_caret_in_unsaved_text_is_there_again_after_a_restart,
    ),
    Test::headless_only(
        "a_file_made_shorter_while_lapce_was_closed_opens_with_its_caret_at_the_end",
        a_file_made_shorter_while_lapce_was_closed_opens_with_its_caret_at_the_end,
    ),
    Test::headless_only(
        "snippet_placeholders_move_with_the_text",
        snippet_placeholders_move_with_the_text,
    ),
    Test::headless_only("a_text_replaced_whole_by_an_edit_keeps_what_stands_on_its_lines", a_text_replaced_whole_by_an_edit_keeps_what_stands_on_its_lines),
    Test::headless_only("a_letter_over_the_whole_text_and_its_undo_leave_the_other_pane_at_the_start", a_letter_over_the_whole_text_and_its_undo_leave_the_other_pane_at_the_start),
    Test::headless_only("a_text_deleted_whole_and_its_undo_leave_the_other_pane_at_the_start", a_text_deleted_whole_and_its_undo_leave_the_other_pane_at_the_start),
    Test::headless_only("a_breakpoint_stays_on_its_line_in_a_text_replaced_whole", a_breakpoint_stays_on_its_line_in_a_text_replaced_whole),
    Test::headless_only(
        "undo_and_redo_of_another_programs_change_keep_the_caret_within_the_text",
        undo_and_redo_of_another_programs_change_keep_the_caret_within_the_text,
    ),
    Test::headless_only(
        "ctrl_u_after_typing_over_the_text_keeps_the_caret_within_it",
        ctrl_u_after_typing_over_the_text_keeps_the_caret_within_it,
    ),
    Test::headless_only(
        "ctrl_u_after_another_program_made_the_file_shorter_keeps_the_caret_within_it",
        ctrl_u_after_another_program_made_the_file_shorter_keeps_the_caret_within_it,
    ),
    Test::headless_only(
        "an_undo_keeps_which_caret_was_made_last",
        an_undo_keeps_which_caret_was_made_last,
    ),
    Test::headless_only("an_edit_during_a_search_is_searched_too", an_edit_during_a_search_is_searched_too),
    Test::headless_only("replace_all_goes_by_the_text_as_it_is", replace_all_goes_by_the_text_as_it_is),
    Test::headless_only(
        "replace_all_of_spaces_joins_no_lines",
        replace_all_of_spaces_joins_no_lines,
    ),
    Test::headless_only(
        "a_switch_of_the_find_acts_on_the_search_that_stands",
        a_switch_of_the_find_acts_on_the_search_that_stands,
    ),
    Test::headless_only(
        "a_switch_of_the_find_acts_on_a_regex_that_stands",
        a_switch_of_the_find_acts_on_a_regex_that_stands,
    ),
    Test::headless_only(
        "each_end_of_a_line_is_gone_to",
        each_end_of_a_line_is_gone_to,
    ),
    Test::headless_only(
        "the_next_match_is_gone_to_past_letters_that_are_one",
        the_next_match_is_gone_to_past_letters_that_are_one,
    ),
    Test::headless_only(
        "next_stays_at_an_emoji_with_the_last_match",
        next_stays_at_an_emoji_with_the_last_match,
    ),
    Test::headless_only(
        "next_stays_at_a_letter_whose_accent_is_the_last_match",
        next_stays_at_a_letter_whose_accent_is_the_last_match,
    ),
    Test::headless_only(
        "a_click_in_the_text_beside_the_find_bar_goes_there",
        crate::find_bar::a_click_in_the_text_beside_the_find_bar_goes_there,
    ),
    Test::headless_only(
        "a_click_on_a_tab_beside_the_split_icons_shows_it",
        a_click_on_a_tab_beside_the_split_icons_shows_it,
    ),
    Test::headless_only("enter_in_the_replace_field_replaces_and_goes_to_the_next", crate::find_bar::enter_in_the_replace_field_replaces_and_goes_to_the_next),
    Test::headless_only("the_match_that_is_found_is_the_one_that_is_replaced", crate::find_bar::the_match_that_is_found_is_the_one_that_is_replaced),
    Test::headless_only("the_match_that_is_selected_or_has_the_caret_in_it_is_replaced", crate::find_bar::the_match_that_is_selected_or_has_the_caret_in_it_is_replaced),
    Test::headless_only("nothing_is_replaced_in_the_old_side_of_a_diff", crate::find_bar::nothing_is_replaced_in_the_old_side_of_a_diff),
    Test::headless_only("replace_next_is_a_command", crate::find_bar::replace_next_is_a_command),
    Test::headless_only("tab_goes_through_the_find_bar_and_back", crate::find_bar::tab_goes_through_the_find_bar_and_back),
    Test::headless_only("tab_goes_by_the_replace_field_where_it_is_open", crate::find_bar::tab_goes_by_the_replace_field_where_it_is_open),
    Test::headless_only("a_button_of_the_find_bar_is_pressed_by_key", crate::find_bar::a_button_of_the_find_bar_is_pressed_by_key),
    Test::headless_only("tab_goes_from_the_search_field_to_its_results", crate::find_bar::tab_goes_from_the_search_field_to_its_results),
    Test::headless_only("enter_on_a_result_goes_to_its_line", crate::find_bar::enter_on_a_result_goes_to_its_line),
    Test::headless_only("a_click_on_a_result_is_where_the_arrow_keys_go_on_from", crate::find_bar::a_click_on_a_result_is_where_the_arrow_keys_go_on_from),
    Test::headless_only("the_results_of_a_search_are_gone_through_by_key", crate::find_bar::the_results_of_a_search_are_gone_through_by_key),
    Test::headless_only("a_click_on_a_switch_leaves_the_keys_to_the_field", crate::find_bar::a_click_on_a_switch_leaves_the_keys_to_the_field),
    Test::headless_only("matches_that_touch_are_replaced_one_by_one", crate::find_bar::matches_that_touch_are_replaced_one_by_one),
    Test::headless_only("the_next_occurrence_shows_its_text_in_the_find_bar", crate::find_bar::the_next_occurrence_shows_its_text_in_the_find_bar),
    Test::headless_only("the_search_field_has_one_line", crate::find_bar::the_search_field_has_one_line),
    Test::headless_only("cmd_f_in_the_search_panel_goes_to_the_find_bar", crate::find_bar::cmd_f_in_the_search_panel_goes_to_the_find_bar),
    Test::headless_only("cmd_f_in_a_panel_that_has_the_keys_goes_to_the_find_bar", crate::find_bar::cmd_f_in_a_panel_that_has_the_keys_goes_to_the_find_bar),
    Test::headless_only("a_click_on_a_button_of_the_find_bar_takes_the_keys_from_the_text", crate::find_bar::a_click_on_a_button_of_the_find_bar_takes_the_keys_from_the_text),
    Test::headless_only("a_click_on_a_button_of_the_other_sides_find_bar_takes_the_keys_there", crate::find_bar::a_click_on_a_button_of_the_other_sides_find_bar_takes_the_keys_there),
    Test::headless_only("the_replace_field_that_a_click_folds_gives_the_keys_to_the_find_field", crate::find_bar::the_replace_field_that_a_click_folds_gives_the_keys_to_the_find_field),
    Test::headless_only("cmd_shift_f_selects_the_text_of_the_search_field", crate::find_bar::cmd_shift_f_selects_the_text_of_the_search_field),
    Test::headless_only("the_find_bar_is_over_the_hidden_lines_of_a_diff", crate::find_bar::the_find_bar_is_over_the_hidden_lines_of_a_diff),
    Test::headless_only("the_find_bar_stays_in_a_narrow_pane", crate::find_bar::the_find_bar_stays_in_a_narrow_pane),
    Test::headless_only("a_match_of_nothing_is_replaced_and_gone_past", a_match_of_nothing_is_replaced_and_gone_past),
    Test::headless_only("the_on_screen_find_goes_to_a_word_after_letters_beyond_ascii", the_on_screen_find_goes_to_a_word_after_letters_beyond_ascii),
    Test::headless_only(
        "each_match_of_nothing_is_replaced",
        each_match_of_nothing_is_replaced,
    ),
    Test::headless_only(
        "a_completion_marks_the_letters_of_its_label_that_match",
        a_completion_marks_the_letters_of_its_label_that_match,
    ),
    Test::headless_only(
        "a_letter_typed_in_the_find_field_is_painted_with_its_matches",
        a_letter_typed_in_the_find_field_is_painted_with_its_matches,
    ),
    Test::headless_only(
        "a_letter_that_leaves_the_palette_empty_is_painted",
        a_letter_that_leaves_the_palette_empty_is_painted,
    ),
    Test::both(
        "go_to_location_from_the_palette_confirms_a_preview_tab",
        go_to_location_from_the_palette_confirms_a_preview_tab,
    ),
    Test::headless_only(
        "an_editor_given_another_file_ignores_the_place_in_the_one_before",
        an_editor_given_another_file_ignores_the_place_in_the_one_before,
    ),
    Test::headless_only(
        "a_rename_edits_every_file_it_opens",
        a_rename_edits_every_file_it_opens,
    ),
    Test::headless_only(
        "a_rename_edits_the_file_that_one_is_in",
        a_rename_edits_the_file_that_one_is_in,
    ),
    Test::headless_only(
        "a_rename_edits_every_file_it_opens_with_tabs_off",
        a_rename_edits_every_file_it_opens_with_tabs_off,
    ),
    Test::headless_only(
        "run_and_debug_waits_for_the_text_of_run_toml",
        run_and_debug_waits_for_the_text_of_run_toml,
    ),
    Test::headless_only(
        "the_palette_shows_items_that_come_after_its_input_and_opens_what_it_shows",
        the_palette_shows_items_that_come_after_its_input_and_opens_what_it_shows,
    ),
    Test::headless_only(
        "a_late_run_toml_leaves_another_palettes_items",
        a_late_run_toml_leaves_another_palettes_items,
    ),
    Test::headless_only(
        "late_files_leave_another_palettes_items",
        late_files_leave_another_palettes_items,
    ),
    Test::headless_only(
        "a_restarted_run_asks_for_run_toml_and_waits",
        a_restarted_run_asks_for_run_toml_and_waits,
    ),
    Test::headless_only(
        "a_restarted_run_waits_for_a_run_toml_that_is_loading",
        a_restarted_run_waits_for_a_run_toml_that_is_loading,
    ),
    Test::headless_only(
        "a_request_right_after_the_start_finds_the_workspace",
        a_request_right_after_the_start_finds_the_workspace,
    ),
    Test::both(
        "a_german_dead_circumflex_in_normal_mode_moves_to_the_first_non_blank",
        a_german_dead_circumflex_in_normal_mode_moves_to_the_first_non_blank,
    ),
    Test::both(
        "the_palette_shows_command_keys_as_this_os_labels_them",
        the_palette_shows_command_keys_as_this_os_labels_them,
    ),
    Test::both(
        "a_scripted_servers_diagnostics_reach_the_status_bar_and_a_change_clears_them",
        a_scripted_servers_diagnostics_reach_the_status_bar_and_a_change_clears_them,
    ),
    Test::headless_only(
        "another_programs_text_is_told_to_a_server_as_saved",
        another_programs_text_is_told_to_a_server_as_saved,
    ),
    Test::headless_only(
        "a_server_that_asks_for_saves_while_it_runs_is_told_of_them",
        a_server_that_asks_for_saves_while_it_runs_is_told_of_them,
    ),
    Test::headless_only(
        "a_server_that_wants_no_saves_is_told_of_none",
        a_server_that_wants_no_saves_is_told_of_none,
    ),
    Test::headless_only("ctrl_space_asks_for_completions_at_the_caret", ctrl_space_asks_for_completions_at_the_caret),
    Test::headless_only("ctrl_space_asks_again_after_an_answer_without_items", ctrl_space_asks_again_after_an_answer_without_items),
    Test::headless_only("a_server_that_is_ready_after_a_letter_is_asked_for_its_completion", a_server_that_is_ready_after_a_letter_is_asked_for_its_completion),
    Test::headless_only("a_server_that_is_ready_after_the_caret_has_left_is_asked_nothing", a_server_that_is_ready_after_the_caret_has_left_is_asked_nothing),
    Test::headless_only("a_list_of_completions_stays_as_another_server_starts", a_list_of_completions_stays_as_another_server_starts),
    Test::headless_only("an_inline_completion_stays_as_another_server_starts", an_inline_completion_stays_as_another_server_starts),
    Test::headless_only("an_inline_completion_asked_for_by_key_is_asked_for_so_once_the_server_is_ready", an_inline_completion_asked_for_by_key_is_asked_for_so_once_the_server_is_ready),
    Test::both(
        "a_scripted_servers_completion_opens_on_typing_and_inserts_the_accepted_item",
        a_scripted_servers_completion_opens_on_typing_and_inserts_the_accepted_item,
    ),
    Test::headless_only(
        "an_inline_completion_asked_for_an_older_text_is_not_shown",
        an_inline_completion_asked_for_an_older_text_is_not_shown,
    ),
    Test::headless_only(
        "an_inline_completion_goes_along_with_the_text_it_is_for",
        an_inline_completion_goes_along_with_the_text_it_is_for,
    ),
    Test::headless_only(
        "an_accepted_inline_completion_takes_the_place_of_what_was_typed_of_it",
        an_accepted_inline_completion_takes_the_place_of_what_was_typed_of_it,
    ),
    Test::headless_only(
        "an_edit_of_another_file_leaves_an_inline_completion",
        an_edit_of_another_file_leaves_an_inline_completion,
    ),
    Test::headless_only(
        "an_inline_completion_ends_with_the_text_it_is_for",
        an_inline_completion_ends_with_the_text_it_is_for,
    ),
    Test::headless_only(
        "an_inline_completion_that_no_longer_fits_is_not_accepted",
        an_inline_completion_that_no_longer_fits_is_not_accepted,
    ),
    Test::headless_only(
        "the_next_inline_completion_is_the_one_shown",
        the_next_inline_completion_is_the_one_shown,
    ),
    Test::headless_only(
        "an_edit_before_the_word_closes_its_completion",
        an_edit_before_the_word_closes_its_completion,
    ),
    Test::headless_only(
        "the_completion_lens_loses_a_letter_for_each_one_typed",
        the_completion_lens_loses_a_letter_for_each_one_typed,
    ),
    Test::headless_only(
        "a_closing_bracket_is_indented_by_the_text_that_is_there",
        a_closing_bracket_is_indented_by_the_text_that_is_there,
    ),
    Test::headless_only(
        "a_bracket_is_looked_for_in_the_text_that_is_there",
        a_bracket_is_looked_for_in_the_text_that_is_there,
    ),
    Test::headless_only(
        "the_scripted_server_receives_initialize_initialized_did_open_then_completion",
        the_scripted_server_receives_initialize_initialized_did_open_then_completion,
    ),
    Test::both(
        "a_server_that_exits_early_leaves_lapce_running_and_is_logged",
        a_server_that_exits_early_leaves_lapce_running_and_is_logged,
    ),
    Test::both(
        "the_problem_panel_lists_diagnostics_by_message_and_severity_while_shown",
        the_problem_panel_lists_diagnostics_by_message_and_severity_while_shown,
    ),
    Test::both(
        "clicking_a_listed_diagnostic_opens_its_file_at_its_location",
        clicking_a_listed_diagnostic_opens_its_file_at_its_location,
    ),
    Test::headless_only(
        "showing_and_hiding_the_problem_panel_repeatedly_raises_nothing",
        showing_and_hiding_the_problem_panel_repeatedly_raises_nothing,
    ),
    Test::headless_only(
        "a_collapsed_file_stays_collapsed_when_the_problem_panel_is_hidden_and_shown",
        a_collapsed_file_stays_collapsed_when_the_problem_panel_is_hidden_and_shown,
    ),
    Test::headless_only(
        "a_scrolled_problem_section_keeps_its_offset_when_the_panel_is_hidden_and_shown",
        a_scrolled_problem_section_keeps_its_offset_when_the_panel_is_hidden_and_shown,
    ),
    // The ceilings are measured on Linux; other OSes differ in keymaps, menus and font metrics.
    #[cfg(target_os = "linux")]
    Test::headless_only(
        "resizing_the_window_stays_within_its_work_budget",
        resizing_the_window_stays_within_its_work_budget,
    ),
    #[cfg(target_os = "linux")]
    Test::headless_only(
        "typing_a_character_in_a_10000_line_file_stays_within_its_work_budget",
        typing_a_character_in_a_10000_line_file_stays_within_its_work_budget,
    ),
    #[cfg(target_os = "linux")]
    Test::headless_only(
        "opening_a_file_from_the_explorer_stays_within_its_work_budget",
        opening_a_file_from_the_explorer_stays_within_its_work_budget,
    ),
    #[cfg(target_os = "linux")]
    Test::headless_only(
        "an_update_of_100_diagnostics_stays_within_its_work_budget",
        an_update_of_100_diagnostics_stays_within_its_work_budget,
    ),
    #[cfg(target_os = "linux")]
    Test::headless_only(
        "an_update_of_100_diagnostics_after_switching_away_from_the_problem_panel_stays_within_its_work_budget",
        an_update_of_100_diagnostics_after_switching_away_from_the_problem_panel_stays_within_its_work_budget,
    ),
    #[cfg(target_os = "linux")]
    Test::headless_only(
        "an_update_of_100_diagnostics_after_closing_the_problem_panel_stays_within_its_work_budget",
        an_update_of_100_diagnostics_after_closing_the_problem_panel_stays_within_its_work_budget,
    ),
    #[cfg(target_os = "linux")]
    Test::headless_only(
        "an_update_of_100_diagnostics_with_the_problem_panel_shown_stays_within_its_work_budget",
        an_update_of_100_diagnostics_with_the_problem_panel_shown_stays_within_its_work_budget,
    ),
    Test::headless_only(
        "each_open_editors_group_is_its_split_from_the_left",
        each_open_editors_group_is_its_split_from_the_left,
    ),
    Test::headless_only(
        "open_editors_follows_a_split_exchange",
        open_editors_follows_a_split_exchange,
    ),
    Test::headless_only(
        "a_file_open_in_two_other_groups_opens_in_the_leftmost",
        a_file_open_in_two_other_groups_opens_in_the_leftmost,
    ),
    Test::headless_only(
        "with_no_active_group_a_file_opens_in_the_leftmost",
        with_no_active_group_a_file_opens_in_the_leftmost,
    ),
    Test::headless_only(
        "settings_controls_fit_a_narrow_settings_list",
        settings_controls_fit_a_narrow_settings_list,
    ),
    Test::headless_only(
        "the_wheel_scrolls_as_far_over_the_gutter_as_over_the_text",
        the_wheel_scrolls_as_far_over_the_gutter_as_over_the_text,
    ),
    Test::headless_only(
        "the_wheel_over_the_folded_lines_of_a_diff_scrolls_as_over_the_text",
        the_wheel_over_the_folded_lines_of_a_diff_scrolls_as_over_the_text,
    ),
    Test::headless_only(
        "a_search_builds_the_files_that_show",
        a_search_builds_the_files_that_show,
    ),
    Test::headless_only(
        "an_editor_tab_dropped_on_another_goes_beside_it",
        an_editor_tab_dropped_on_another_goes_beside_it,
    ),
    Test::headless_only(
        "a_window_tab_dropped_on_another_goes_beside_it",
        a_window_tab_dropped_on_another_goes_beside_it,
    ),
    Test::headless_only("each_tab_has_the_name_of_its_branch", crate::tab_names::each_tab_has_the_name_of_its_branch),
    Test::headless_only("a_long_name_of_a_branch_stays_in_its_tab", crate::tab_names::a_long_name_of_a_branch_stays_in_its_tab),
    Test::headless_only("a_branch_in_parts_loses_its_front_in_its_tab", crate::tab_names::a_branch_in_parts_loses_its_front_in_its_tab),
    Test::headless_only("a_tab_of_another_machine_has_the_name_of_its_folder_till_it_is_reached", crate::tab_names::a_tab_of_another_machine_has_the_name_of_its_folder_till_it_is_reached),
    Test::headless_only(
        "an_editor_tab_closed_while_dragged_onto_a_tab_moves_nothing",
        an_editor_tab_closed_while_dragged_onto_a_tab_moves_nothing,
    ),
    Test::headless_only(
        "an_editor_tab_closed_while_dragged_onto_an_editor_moves_nothing",
        an_editor_tab_closed_while_dragged_onto_an_editor_moves_nothing,
    ),
    Test::headless_only(
        "an_editor_tab_closed_while_dragged_onto_an_editors_edge_moves_nothing",
        an_editor_tab_closed_while_dragged_onto_an_editors_edge_moves_nothing,
    ),
    Test::headless_only(
        "an_editor_tab_closed_while_dragged_moves_no_other",
        an_editor_tab_closed_while_dragged_moves_no_other,
    ),
    Test::headless_only(
        "a_window_tab_closed_while_dragged_moves_nothing",
        a_window_tab_closed_while_dragged_moves_nothing,
    ),
    Test::headless_only(
        "a_file_dropped_over_an_editor_opens",
        a_file_dropped_over_an_editor_opens,
    ),
    Test::headless_only(
        "a_diff_scrolls_as_far_as_the_lines_it_shows",
        a_diff_scrolls_as_far_as_the_lines_it_shows,
    ),
    Test::headless_only("a_diff_goes_to_a_caret_put_somewhere_while_it_was_not_in_front", diff::a_diff_goes_to_a_caret_put_somewhere_while_it_was_not_in_front),
    Test::headless_only("a_diff_keeps_its_place_in_new_views", diff::a_diff_keeps_its_place_in_new_views),
    Test::headless_only("a_diff_with_its_left_side_in_front_keeps_its_place_in_new_views", diff::a_diff_with_its_left_side_in_front_keeps_its_place_in_new_views),
    Test::headless_only("a_wrapped_diff_keeps_its_place_in_new_views", diff::a_wrapped_diff_keeps_its_place_in_new_views),
    Test::headless_only("another_file_in_an_editor_holds_its_own_first_line", first_line::another_file_in_an_editor_holds_its_own_first_line),
    Test::headless_only("an_edit_above_the_view_in_a_line_higher_than_it_leaves_the_view", first_line::an_edit_above_the_view_in_a_line_higher_than_it_leaves_the_view),
    Test::headless_only("a_view_at_the_end_of_wrapped_text_is_split", first_line::a_view_at_the_end_of_wrapped_text_is_split),
    Test::headless_only("a_view_at_the_top_stays_there_when_it_is_split", first_line::a_view_at_the_top_stays_there_when_it_is_split),
    Test::headless_only("the_first_line_stays_in_a_view_made_anew", first_line::the_first_line_stays_in_a_view_made_anew),
    Test::headless_only("a_view_scrolled_sideways_stays_there_over_an_edit_above_it", first_line::a_view_scrolled_sideways_stays_there_over_an_edit_above_it),
    Test::headless_only("a_file_closed_behind_another_tab_opens_at_its_start", first_line::a_file_closed_behind_another_tab_opens_at_its_start),
    Test::headless_only("a_file_closed_while_scrolled_sideways_opens_there", first_line::a_file_closed_while_scrolled_sideways_opens_there),
    Test::headless_only("a_view_far_down_scrolled_sideways_is_split_there", first_line::a_view_far_down_scrolled_sideways_is_split_there),
    Test::headless_only("a_file_closed_far_down_and_scrolled_sideways_opens_there", first_line::a_file_closed_far_down_and_scrolled_sideways_opens_there),
    Test::headless_only("a_file_that_comes_back_into_its_tab_is_scrolled_sideways_there", first_line::a_file_that_comes_back_into_its_tab_is_scrolled_sideways_there),
    Test::headless_only("a_jump_back_into_another_files_tab_is_scrolled_sideways_there", first_line::a_jump_back_into_another_files_tab_is_scrolled_sideways_there),
    Test::headless_only("a_file_scrolled_sideways_far_down_is_there_after_a_restart", first_line::a_file_scrolled_sideways_far_down_is_there_after_a_restart),
    Test::headless_only("a_view_that_jumped_sideways_does_not_go_back_at_the_next_edit", first_line::a_view_that_jumped_sideways_does_not_go_back_at_the_next_edit),
    Test::headless_only("a_view_that_was_scrolled_and_jumped_does_not_go_back_at_the_next_edit", first_line::a_view_that_was_scrolled_and_jumped_does_not_go_back_at_the_next_edit),
    Test::headless_only("an_editor_scrolled_sideways_is_split_there", first_line::an_editor_scrolled_sideways_is_split_there),
    Test::headless_only("the_first_line_stays_in_a_view_made_anew_where_lines_wrap", first_line::the_first_line_stays_in_a_view_made_anew_where_lines_wrap),
    Test::headless_only("the_first_line_stays_over_letters_typed_in_view", first_line::the_first_line_stays_over_letters_typed_in_view),
    Test::headless_only("letters_go_in_at_the_end_of_a_text_whose_lines_wrap", first_line::letters_go_in_at_the_end_of_a_text_whose_lines_wrap),
    Test::headless_only("the_first_line_stays_over_letters_typed_in_view_where_lines_wrap", first_line::the_first_line_stays_over_letters_typed_in_view_where_lines_wrap),
    Test::headless_only("the_first_line_stays_when_a_line_right_above_it_is_laid_out", first_line::the_first_line_stays_when_a_line_right_above_it_is_laid_out),
    Test::headless_only("a_touchpad_goes_up_through_wrapped_lines", first_line::a_touchpad_goes_up_through_wrapped_lines),
    Test::headless_only("a_long_swipe_goes_up_through_wrapped_lines", first_line::a_long_swipe_goes_up_through_wrapped_lines),
    Test::headless_only("a_wheel_goes_up_through_wrapped_lines", first_line::a_wheel_goes_up_through_wrapped_lines),
    Test::headless_only("a_touchpad_goes_up_through_wrapped_code_that_gets_its_colours", first_line::a_touchpad_goes_up_through_wrapped_code_that_gets_its_colours),
    Test::headless_only("the_first_line_stays_over_each_letter_above_it_at_many_places", first_line::the_first_line_stays_over_each_letter_above_it_at_many_places),
    Test::headless_only("the_first_line_stays_when_all_lines_are_laid_out_anew_twice", first_line::the_first_line_stays_when_all_lines_are_laid_out_anew_twice),
    Test::headless_only("the_first_line_stays_over_a_change_above_it", first_line::the_first_line_stays_over_a_change_above_it),
    Test::headless_only("the_first_line_stays_over_a_change_above_it_where_lines_wrap", first_line::the_first_line_stays_over_a_change_above_it_where_lines_wrap),
    Test::headless_only("a_letter_looks_at_the_errors_of_the_lines_in_view_alone", line_errors::a_letter_looks_at_the_errors_of_the_lines_in_view_alone),
    Test::headless_only("an_error_over_lines_has_its_message_on_the_last_one", line_errors::an_error_over_lines_has_its_message_on_the_last_one),
    Test::headless_only("a_caret_that_jumps_in_wrapped_prose_is_in_a_narrow_and_high_view", first_line::a_caret_that_jumps_in_wrapped_prose_is_in_a_narrow_and_high_view),
    Test::headless_only("a_file_of_wrapped_prose_opened_at_a_line_shows_it", first_line::a_file_of_wrapped_prose_opened_at_a_line_shows_it),
    Test::headless_only("a_file_that_is_loaded_and_opened_at_a_line_shows_it", first_line::a_file_that_is_loaded_and_opened_at_a_line_shows_it),
    Test::headless_only("a_jump_back_in_wrapped_text_shows_its_caret", first_line::a_jump_back_in_wrapped_text_shows_its_caret),
    Test::headless_only("a_file_shown_beside_and_opened_at_a_line_shows_it", first_line::a_file_shown_beside_and_opened_at_a_line_shows_it),
    Test::headless_only("a_file_opened_at_a_place_of_the_scroll_goes_there", first_line::a_file_opened_at_a_place_of_the_scroll_goes_there),
    Test::headless_only("a_caret_that_jumps_into_a_long_line_is_in_a_high_view", first_line::a_caret_that_jumps_into_a_long_line_is_in_a_high_view),
    Test::headless_only("a_caret_that_goes_by_pages_in_wrapped_prose_is_in_view", first_line::a_caret_that_goes_by_pages_in_wrapped_prose_is_in_view),
    Test::headless_only("a_caret_that_goes_by_pages_in_wrapped_prose_is_in_a_high_view", first_line::a_caret_that_goes_by_pages_in_wrapped_prose_is_in_a_high_view),
    Test::headless_only("a_caret_that_jumps_in_wrapped_prose_is_in_view", first_line::a_caret_that_jumps_in_wrapped_prose_is_in_view),
    Test::headless_only("a_blink_and_a_scroll_look_for_no_brackets", brackets::a_blink_and_a_scroll_look_for_no_brackets),
    Test::headless_only("the_brackets_around_the_caret_go_along_with_it", brackets::the_brackets_around_the_caret_go_along_with_it),
    Test::headless_only("the_brackets_around_the_caret_are_those_of_a_new_parse", brackets::the_brackets_around_the_caret_are_those_of_a_new_parse),
    Test::headless_only("an_edit_behind_the_caret_moves_the_closing_bracket", brackets::an_edit_behind_the_caret_moves_the_closing_bracket),
    Test::headless_only("another_file_at_the_same_caret_has_its_own_brackets", brackets::another_file_at_the_same_caret_has_its_own_brackets),
    Test::headless_only("scope_lines_are_shown_without_the_brackets", brackets::scope_lines_are_shown_without_the_brackets),
    Test::headless_only("brackets_far_away_are_not_looked_for_in_plain_text", brackets::brackets_far_away_are_not_looked_for_in_plain_text),
    Test::headless_only("a_drag_after_a_double_click_goes_on_by_words", crate::drag_selection::a_drag_after_a_double_click_goes_on_by_words),
    Test::headless_only("a_drag_by_words_takes_the_signs_up_to_the_pointer", crate::drag_selection::a_drag_by_words_takes_the_signs_up_to_the_pointer),
    Test::headless_only("a_drag_by_words_in_visual_mode_takes_the_signs_up_to_the_pointer", crate::drag_selection::a_drag_by_words_in_visual_mode_takes_the_signs_up_to_the_pointer),
    Test::headless_only("a_drag_after_a_triple_click_goes_on_by_lines", crate::drag_selection::a_drag_after_a_triple_click_goes_on_by_lines),
    Test::headless_only("a_drag_after_one_click_goes_on_by_letters", crate::drag_selection::a_drag_after_one_click_goes_on_by_letters),
    Test::headless_only("a_drag_of_another_selection_leaves_the_first", crate::drag_selection::a_drag_of_another_selection_leaves_the_first),
    Test::headless_only("a_drag_in_visual_mode_goes_on_by_words_and_lines", crate::drag_selection::a_drag_in_visual_mode_goes_on_by_words_and_lines),
    Test::headless_only("wrapped_text_does_not_scroll_sideways", wrapped::wrapped_text_does_not_scroll_sideways),
    Test::headless_only("the_caret_at_a_rows_end_is_beside_the_scroll_bar", wrapped::the_caret_at_a_rows_end_is_beside_the_scroll_bar),
    Test::headless_only("wrapped_text_ends_before_the_scroll_bar", wrapped::wrapped_text_ends_before_the_scroll_bar),
    Test::headless_only("wrapped_text_is_as_high_as_the_rows_that_are_known", wrapped::wrapped_text_is_as_high_as_the_rows_that_are_known),
    Test::headless_only("a_caret_line_below_the_view_counts_with_all_its_rows", wrapped::a_caret_line_below_the_view_counts_with_all_its_rows),
    Test::headless_only("a_scroll_through_rows_that_are_known_lays_nothing_out", wrapped::a_scroll_through_rows_that_are_known_lays_nothing_out),
    Test::headless_only("a_far_jump_puts_the_carets_row_at_the_middle_and_a_near_one_leaves_the_lines", wrapped::a_far_jump_puts_the_carets_row_at_the_middle_and_a_near_one_leaves_the_lines),
    Test::headless_only("the_caret_is_in_a_view_lower_than_the_lines_around_it", wrapped::the_caret_is_in_a_view_lower_than_the_lines_around_it),
    Test::headless_only("the_end_of_the_scroll_goes_along_with_its_setting", wrapped::the_end_of_the_scroll_goes_along_with_its_setting),
    Test::headless_only("a_drag_selects_in_a_terminal", terminal::a_drag_selects_in_a_terminal),
    Test::headless_only("two_clicks_select_a_word_in_a_terminal_and_three_a_line", terminal::two_clicks_select_a_word_in_a_terminal_and_three_a_line),
    Test::headless_only("a_drag_past_the_edge_of_a_terminal_scrolls_it", terminal::a_drag_past_the_edge_of_a_terminal_scrolls_it),
    Test::headless_only("ctrl_and_a_click_in_a_terminal_open_the_file_named_there", terminal::ctrl_and_a_click_in_a_terminal_open_the_file_named_there),
    Test::headless_only("a_right_click_on_what_is_selected_in_a_terminal_copies_it", terminal::a_right_click_on_what_is_selected_in_a_terminal_copies_it),
    Test::headless_only("a_single_line_field_is_edited_by_the_pointer", terminal::a_single_line_field_is_edited_by_the_pointer),
    Test::headless_only("the_wheel_is_the_cursor_keys_of_a_program_on_the_other_screen", crate::terminal::the_wheel_is_the_cursor_keys_of_a_program_on_the_other_screen),
    Test::headless_only("the_cursor_keys_go_by_what_the_terminals_program_asks_for", terminal::the_cursor_keys_go_by_what_the_terminals_program_asks_for),
    Test::headless_only("what_an_input_method_commits_goes_to_a_terminals_program", terminal::what_an_input_method_commits_goes_to_a_terminals_program),
    Test::headless_only("what_is_composed_shows_at_a_terminals_caret", terminal::what_is_composed_shows_at_a_terminals_caret),
    Test::headless_only("what_is_composed_fits_a_terminals_row", terminal::what_is_composed_fits_a_terminals_row),
    Test::headless_only("a_terminal_scrolled_up_shows_its_caret_for_what_is_composed", terminal::a_terminal_scrolled_up_shows_its_caret_for_what_is_composed),
    Test::headless_only("what_is_composed_is_in_the_terminal_that_has_the_focus", terminal::what_is_composed_is_in_the_terminal_that_has_the_focus),
    Test::headless_only("nothing_is_composed_in_a_terminal_in_vims_normal_mode", terminal::nothing_is_composed_in_a_terminal_in_vims_normal_mode),
    Test::headless_only("two_clicks_select_a_word_in_a_single_line_field_and_three_all", terminal::two_clicks_select_a_word_in_a_single_line_field_and_three_all),
    Test::headless_only("the_commit_box_and_lapce_agree_on_the_focus", commit_box::the_commit_box_and_lapce_agree_on_the_focus),
    Test::headless_only("typing_leaves_the_commit_box_with_lapces_focus", commit_box::typing_leaves_the_commit_box_with_lapces_focus),
    Test::headless_only("a_shortcut_of_two_keys_works_in_the_commit_box", commit_box::a_shortcut_of_two_keys_works_in_the_commit_box),
    Test::headless_only("the_commit_box_is_edited_by_pointer_and_clipboard", commit_box::the_commit_box_is_edited_by_pointer_and_clipboard),
    Test::headless_only("an_editor_has_its_input_method_after_the_commit_box", commit_box::an_editor_has_its_input_method_after_the_commit_box),
    Test::headless_only("an_input_method_is_off_in_the_file_explorer_after_a_palette_too", crate::input_method::an_input_method_is_off_in_the_file_explorer_after_a_palette_too),
    Test::headless_only("an_input_method_is_off_in_an_alert_and_on_after_it", crate::input_method::an_input_method_is_off_in_an_alert_and_on_after_it),
    Test::headless_only("an_input_method_is_on_in_the_name_of_a_file_in_the_explorer", crate::input_method::an_input_method_is_on_in_the_name_of_a_file_in_the_explorer),
    Test::headless_only("an_input_method_is_on_in_the_fields_of_the_settings_alone", crate::input_method::an_input_method_is_on_in_the_fields_of_the_settings_alone),
    Test::headless_only("an_editor_in_normal_mode_has_no_input_method_after_the_commit_box", commit_box::an_editor_in_normal_mode_has_no_input_method_after_the_commit_box),
    Test::headless_only("a_click_on_the_icon_of_a_related_place_in_the_problems_opens_it", a_click_on_the_icon_of_a_related_place_in_the_problems_opens_it),
    Test::headless_only("a_click_on_the_arrow_of_a_file_in_the_problems_folds_it", a_click_on_the_arrow_of_a_file_in_the_problems_folds_it),
    Test::headless_only("a_file_is_ticked_and_unticked_in_source_control_by_the_pointer", a_file_is_ticked_and_unticked_in_source_control_by_the_pointer),
    Test::headless_only("tab_goes_from_the_commit_box_to_commit_and_the_ticks_of_the_files_and_back", commit_box::tab_goes_from_the_commit_box_to_commit_and_the_ticks_of_the_files_and_back),
    Test::headless_only("enter_on_commit_commits", crate::commit_box::enter_on_commit_commits),
    Test::headless_only("space_on_commit_commits", crate::commit_box::space_on_commit_commits),
    Test::headless_only("a_commit_message_is_there_after_a_restart_until_its_commit", crate::commit_box::a_commit_message_is_there_after_a_restart_until_its_commit),
    Test::headless_only("what_is_composed_in_the_commit_box_is_kept_by_a_quit", crate::commit_box::what_is_composed_in_the_commit_box_is_kept_by_a_quit),
    Test::headless_only("an_open_diff_follows_a_commit_made_in_lapce", crate::source_control::an_open_diff_follows_a_commit_made_in_lapce),
    Test::headless_only("an_open_diff_and_the_change_marks_follow_a_commit_of_a_part", crate::source_control::an_open_diff_and_the_change_marks_follow_a_commit_of_a_part),
    Test::headless_only("an_open_diff_of_a_renamed_file_follows_its_commit", crate::source_control::an_open_diff_of_a_renamed_file_follows_its_commit),
    Test::headless_only("a_click_beside_the_commit_box_leaves_the_keys_to_it", commit_box::a_click_beside_the_commit_box_leaves_the_keys_to_it),
    Test::headless_only("a_right_click_in_the_commit_box_shows_its_menu", commit_box::a_right_click_in_the_commit_box_shows_its_menu),
    #[cfg(target_os = "macos")]
    Test::headless_only("a_bound_key_with_option_is_lapces_in_the_commit_box", commit_box::a_bound_key_with_option_is_lapces_in_the_commit_box),
    Test::headless_only("an_input_method_writes_in_the_commit_box", commit_box::an_input_method_writes_in_the_commit_box),
    Test::headless_only("a_letter_in_a_long_commit_message_costs_what_it_does_in_a_short_one", commit_box::a_letter_in_a_long_commit_message_costs_what_it_does_in_a_short_one),
    Test::headless_only("the_extension_search_and_lapce_agree_on_the_focus", extension_search::the_extension_search_and_lapce_agree_on_the_focus),
    Test::headless_only("the_extension_search_is_edited_by_keys_pointer_and_clipboard", extension_search::the_extension_search_is_edited_by_keys_pointer_and_clipboard),
    Test::headless_only("an_input_method_writes_in_the_extension_search_and_the_editor_has_its_own_after_it", extension_search::an_input_method_writes_in_the_extension_search_and_the_editor_has_its_own_after_it),
    Test::headless_only("a_shortcut_of_two_keys_works_in_the_extension_search", extension_search::a_shortcut_of_two_keys_works_in_the_extension_search),
    Test::headless_only("tab_leaves_the_focus_in_the_extension_search", extension_search::tab_leaves_the_focus_in_the_extension_search),
    Test::headless_only("a_click_beside_the_extension_search_leaves_the_keys_to_it", extension_search::a_click_beside_the_extension_search_leaves_the_keys_to_it),
    Test::headless_only("a_right_click_in_the_extension_search_shows_its_menu", extension_search::a_right_click_in_the_extension_search_shows_its_menu),
    Test::headless_only("the_edit_menu_edits_the_editor", edit_menu::the_edit_menu_edits_the_editor),
    Test::headless_only("the_edit_menu_edits_the_commit_message", edit_menu::the_edit_menu_edits_the_commit_message),
    Test::headless_only("the_edit_menu_edits_the_extension_search", edit_menu::the_edit_menu_edits_the_extension_search),
    Test::headless_only("the_edit_menu_edits_the_global_search", edit_menu::the_edit_menu_edits_the_global_search),
    Test::headless_only("the_edit_menu_edits_the_palette", edit_menu::the_edit_menu_edits_the_palette),
    Test::headless_only("the_edit_menu_edits_find", edit_menu::the_edit_menu_edits_find),
    Test::headless_only("the_edit_menu_edits_replace", edit_menu::the_edit_menu_edits_replace),
    Test::headless_only("the_edit_menu_edits_a_settings_field", edit_menu::the_edit_menu_edits_a_settings_field),
    #[cfg(target_os = "macos")]
    Test::headless_only("the_edit_menu_edits_a_name_in_the_explorer", edit_menu::the_edit_menu_edits_a_name_in_the_explorer),
    Test::headless_only("the_edit_menu_pastes_into_the_terminal", edit_menu::the_edit_menu_pastes_into_the_terminal),
    Test::headless_only("the_edit_menu_does_nothing_where_no_text_has_the_focus", edit_menu::the_edit_menu_does_nothing_where_no_text_has_the_focus),
    Test::headless_only("the_menu_in_the_title_edits_the_field_it_took_the_focus_from", edit_menu::the_menu_in_the_title_edits_the_field_it_took_the_focus_from),
    Test::headless_only("the_edit_menu_does_nothing_behind_an_alert", edit_menu::the_edit_menu_does_nothing_behind_an_alert),
    Test::headless_only("the_edit_menu_edits_the_editor_after_a_field_is_closed", edit_menu::the_edit_menu_edits_the_editor_after_a_field_is_closed),
    Test::headless_only("typing_in_prose_that_is_not_wrapped_is_laid_out_once", wrapped::typing_in_prose_that_is_not_wrapped_is_laid_out_once),
    Test::headless_only("typing_in_prose_wrapped_at_the_editor_is_laid_out_once", wrapped::typing_in_prose_wrapped_at_the_editor_is_laid_out_once),
    Test::headless_only("typing_in_prose_wrapped_at_a_width_is_laid_out_once", wrapped::typing_in_prose_wrapped_at_a_width_is_laid_out_once),
    Test::headless_only("the_first_line_stays_whenever_the_rows_above_it_change", first_line::the_first_line_stays_whenever_the_rows_above_it_change),
    Test::headless_only("an_edit_above_the_end_of_wrapped_text_leaves_the_view", first_line::an_edit_above_the_end_of_wrapped_text_leaves_the_view),
    Test::headless_only("a_view_deep_in_wrapped_text_is_split_at_its_first_line", first_line::a_view_deep_in_wrapped_text_is_split_at_its_first_line),
    Test::headless_only("a_file_that_is_open_and_is_opened_again_keeps_its_place", first_line::a_file_that_is_open_and_is_opened_again_keeps_its_place),
    Test::headless_only("a_wrapped_file_keeps_its_rows_behind_another_tab", first_line::a_wrapped_file_keeps_its_rows_behind_another_tab),
    Test::headless_only("an_edit_in_one_pane_leaves_the_other_where_it_is", caret::an_edit_in_one_pane_leaves_the_other_where_it_is),
    Test::headless_only("an_edit_in_a_pane_goes_to_its_caret_after_one_in_the_other", caret::an_edit_in_a_pane_goes_to_its_caret_after_one_in_the_other),
    Test::headless_only("another_programs_text_leaves_the_views_where_they_are", caret::another_programs_text_leaves_the_views_where_they_are),
    Test::headless_only("a_save_that_formats_leaves_the_view_where_it_is", caret::a_save_that_formats_leaves_the_view_where_it_is),
    Test::headless_only("an_autosave_that_formats_leaves_the_view_where_it_is", caret::an_autosave_that_formats_leaves_the_view_where_it_is),
    Test::headless_only("an_edit_in_a_split_diff_leaves_the_other_copy_where_it_is", caret::an_edit_in_a_split_diff_leaves_the_other_copy_where_it_is),
    Test::headless_only("an_edit_beside_a_diff_leaves_the_diff_where_it_is", caret::an_edit_beside_a_diff_leaves_the_diff_where_it_is),
    Test::headless_only("a_diffs_sides_stand_level_where_lines_wrap", diff::a_diffs_sides_stand_level_where_lines_wrap),
    Test::headless_only("a_wrapped_diff_scrolls_to_its_last_row", diff::a_wrapped_diff_scrolls_to_its_last_row),
    Test::headless_only("a_click_on_a_diffs_hatched_area_goes_to_the_line_above_it", diff::a_click_on_a_diffs_hatched_area_goes_to_the_line_above_it),
    Test::headless_only("a_letter_typed_into_a_wrapped_diff_leaves_its_sides_level", diff::a_letter_typed_into_a_wrapped_diff_leaves_its_sides_level),
    Test::headless_only("a_view_that_the_end_holds_short_keeps_the_line_it_got", diff::a_view_that_the_end_holds_short_keeps_the_line_it_got),
    Test::headless_only("a_view_back_at_the_end_keeps_the_line_it_got", diff::a_view_back_at_the_end_keeps_the_line_it_got),
    Test::headless_only("a_view_held_short_goes_back_with_the_width", diff::a_view_held_short_goes_back_with_the_width),
    Test::headless_only("a_view_held_short_stays_as_a_bar_opens", diff::a_view_held_short_stays_as_a_bar_opens),
    Test::headless_only("a_higher_window_keeps_an_editors_first_line", diff::a_higher_window_keeps_an_editors_first_line),
    Test::headless_only("a_higher_window_keeps_the_first_line_of_a_diff_that_wraps_at_a_width", diff::a_higher_window_keeps_the_first_line_of_a_diff_that_wraps_at_a_width),
    Test::headless_only("a_view_at_the_end_stays_as_lines_above_go", diff::a_view_at_the_end_stays_as_lines_above_go),
    Test::headless_only("a_jump_above_the_first_line_in_view_leaves_the_sides_level", diff::a_jump_above_the_first_line_in_view_leaves_the_sides_level),
    Test::headless_only("an_editor_scrolls_to_its_end_after_the_bottom_panel_goes", diff::an_editor_scrolls_to_its_end_after_the_bottom_panel_goes),
    Test::headless_only("a_view_within_a_row_stays_within_it", diff::a_view_within_a_row_stays_within_it),
    Test::headless_only("a_diff_scrolled_sideways_stays_there_as_it_goes_up_and_down", diff::a_diff_scrolled_sideways_stays_there_as_it_goes_up_and_down),
    Test::headless_only("a_diff_goes_a_pixel_sideways", diff::a_diff_goes_a_pixel_sideways),
    Test::headless_only("a_diff_is_where_it_was_after_a_restart", diff::a_diff_is_where_it_was_after_a_restart),
    Test::headless_only("a_diff_behind_is_where_it_was_after_two_restarts", diff::a_diff_behind_is_where_it_was_after_two_restarts),
    Test::headless_only("a_diff_stored_before_it_is_compared_opens_at_its_first_difference", diff::a_diff_stored_before_it_is_compared_opens_at_its_first_difference),
    Test::headless_only("a_diff_scrolled_sideways_is_split_there", diff::a_diff_scrolled_sideways_is_split_there),
    Test::headless_only("the_next_diff_of_a_tab_in_front_starts_at_the_left", diff::the_next_diff_of_a_tab_in_front_starts_at_the_left),
    Test::headless_only("the_next_diff_of_a_tab_behind_starts_at_the_left", diff::the_next_diff_of_a_tab_behind_starts_at_the_left),
    Test::headless_only("the_next_diff_of_a_tab_in_front_starts_at_the_left_after_a_restart", diff::the_next_diff_of_a_tab_in_front_starts_at_the_left_after_a_restart),
    Test::headless_only("the_next_diff_of_a_tab_behind_starts_at_the_left_after_a_restart", diff::the_next_diff_of_a_tab_behind_starts_at_the_left_after_a_restart),
    Test::headless_only("the_sides_of_a_diff_are_level_at_the_right_in_a_wider_view", diff::the_sides_of_a_diff_are_level_at_the_right_in_a_wider_view),
    Test::headless_only("a_diff_is_where_it_was_on_its_old_side_after_a_restart", diff::a_diff_is_where_it_was_on_its_old_side_after_a_restart),
    Test::headless_only("hidden_lines_shown_above_the_view_give_it_another_first_line", diff::hidden_lines_shown_above_the_view_give_it_another_first_line),
    Test::headless_only("a_diff_opens_three_rows_above_a_difference_that_is_far_down", diff::a_diff_opens_three_rows_above_a_difference_that_is_far_down),
    Test::headless_only("a_diff_whose_rows_change_as_it_opens_shows_three_rows_above_the_difference", diff::a_diff_whose_rows_change_as_it_opens_shows_three_rows_above_the_difference),
    Test::headless_only("a_diff_whose_view_goes_to_its_first_line_opens_at_the_difference", diff::a_diff_whose_view_goes_to_its_first_line_opens_at_the_difference),
    Test::headless_only("a_diff_after_another_one_opens_at_the_difference", diff::a_diff_after_another_one_opens_at_the_difference),
    Test::headless_only("a_caret_put_before_the_changes_come_is_in_view_after_them", diff::a_caret_put_before_the_changes_come_is_in_view_after_them),
    Test::headless_only("a_diff_first_seen_after_its_changes_came_opens_at_the_difference", diff::a_diff_first_seen_after_its_changes_came_opens_at_the_difference),
    Test::headless_only("a_caret_put_before_the_changes_come_is_left_there", diff::a_caret_put_before_the_changes_come_is_left_there),
    Test::headless_only("a_drag_over_a_bar_selects_what_the_pointer_has_passed", diff::a_drag_over_a_bar_selects_what_the_pointer_has_passed),
    Test::headless_only("a_diff_has_a_row_for_the_empty_line_at_its_end", diff::a_diff_has_a_row_for_the_empty_line_at_its_end),
    Test::headless_only("the_next_and_the_previous_difference_go_from_block_to_block", diff::the_next_and_the_previous_difference_go_from_block_to_block),
    Test::headless_only("a_difference_out_of_view_has_three_rows_above_it", diff::a_difference_out_of_view_has_three_rows_above_it),
    Test::headless_only("a_difference_that_does_not_fit_begins_at_the_top", diff::a_difference_that_does_not_fit_begins_at_the_top),
    Test::headless_only("a_difference_in_view_leaves_the_view", diff::a_difference_in_view_leaves_the_view),
    Test::headless_only("a_difference_of_lines_gone_from_the_top_is_gone_to", diff::a_difference_of_lines_gone_from_the_top_is_gone_to),
    Test::headless_only("a_key_with_shift_goes_to_a_difference_and_selects_nothing", diff::a_key_with_shift_goes_to_a_difference_and_selects_nothing),
    Test::headless_only("a_gap_that_does_not_fit_begins_under_the_line_above_it", diff::a_gap_that_does_not_fit_begins_under_the_line_above_it),
    Test::headless_only("a_difference_that_fits_is_in_view_whole", diff::a_difference_that_fits_is_in_view_whole),
    Test::headless_only("a_plugins_page_moves_to_a_new_group", diff::a_plugins_page_moves_to_a_new_group),
    Test::headless_only("a_tab_of_another_kind_moves_to_a_new_group", diff::a_tab_of_another_kind_moves_to_a_new_group),
    Test::headless_only("a_diff_whose_split_goes_moves_up_with_its_group", diff::a_diff_whose_split_goes_moves_up_with_its_group),
    Test::headless_only("a_diffs_tab_dropped_in_another_group_goes_there", diff::a_diffs_tab_dropped_in_another_group_goes_there),
    Test::headless_only("a_diffs_tab_dropped_at_the_edge_makes_a_group_of_it", diff::a_diffs_tab_dropped_at_the_edge_makes_a_group_of_it),
    Test::headless_only("a_diff_moved_to_another_group_stays_whole", diff::a_diff_moved_to_another_group_stays_whole),
    Test::headless_only("a_heads_text_that_comes_after_the_close_finds_nobody", diff::a_heads_text_that_comes_after_the_close_finds_nobody),
    Test::headless_only("a_split_diff_keeps_the_head_until_both_are_closed", diff::a_split_diff_keeps_the_head_until_both_are_closed),
    Test::headless_only("a_diff_asked_for_again_keeps_its_head", diff::a_diff_asked_for_again_keeps_its_head),
    Test::headless_only("another_file_in_a_diffs_tab_lets_go_of_the_firsts_head", diff::another_file_in_a_diffs_tab_lets_go_of_the_firsts_head),
    Test::headless_only("the_changes_since_a_commit_have_its_text_and_the_live_file", review::the_changes_since_a_commit_have_its_text_and_the_live_file),
    Test::headless_only("a_saved_diff_opens_at_its_commit", review::a_saved_diff_opens_at_its_commit),
    Test::headless_only("an_old_text_that_cannot_be_read_is_told", review::an_old_text_that_cannot_be_read_is_told),
    Test::headless_only("the_remote_url_of_an_old_text_has_its_commit", review::the_remote_url_of_an_old_text_has_its_commit),
    Test::headless_only("a_review_takes_the_answers_to_the_base_it_has", review::a_review_takes_the_answers_to_the_base_it_has),
    Test::headless_only("the_panel_lists_branches_and_worktrees", branches_panel::the_panel_lists_branches_and_worktrees),
    Test::headless_only("the_keys_go_through_the_work_and_open_what_is_merged", branches_panel::the_keys_go_through_the_work_and_open_what_is_merged),
    Test::headless_only("the_order_stands_still_under_the_pointer_and_with_the_keys", branches_panel::the_order_stands_still_under_the_pointer_and_with_the_keys),
    Test::headless_only("a_worktree_opens_in_a_tab_or_comes_to_the_front", branches_panel::a_worktree_opens_in_a_tab_or_comes_to_the_front),
    Test::headless_only("a_double_click_opens_a_worktree_and_nothing_in_it", branches_panel::a_double_click_opens_a_worktree_and_nothing_in_it),
    Test::headless_only("a_double_click_that_brings_another_window_opens_nothing_in_it", branches_panel::a_double_click_that_brings_another_window_opens_nothing_in_it),
    Test::headless_only("enter_presses_a_button_after_a_double_click", branches_panel::enter_presses_a_button_after_a_double_click),
    Test::headless_only("the_menu_of_a_worktree_opens_it_here_or_in_a_window", branches_panel::the_menu_of_a_worktree_opens_it_here_or_in_a_window),
    Test::headless_only("a_worktree_that_has_gone_is_told_of", branches_panel::a_worktree_that_has_gone_is_told_of),
    Test::headless_only("a_worktree_of_another_machine_opens_there", branches_panel::a_worktree_of_another_machine_opens_there),
    Test::headless_only("a_branch_gets_a_worktree_once_a_person_says_yes", crate::new_worktree::a_branch_gets_a_worktree_once_a_person_says_yes),
    Test::headless_only("a_second_enter_does_nothing_while_git_makes_a_worktree", crate::new_worktree::a_second_enter_does_nothing_while_git_makes_a_worktree),
    Test::headless_only("a_worktree_does_not_open_over_a_text_that_is_typed", crate::new_worktree::a_worktree_does_not_open_over_a_text_that_is_typed),
    Test::headless_only("a_worktree_does_not_open_over_a_terminal_that_is_typed_in", crate::new_worktree::a_worktree_does_not_open_over_a_terminal_that_is_typed_in),
    Test::headless_only("a_worktree_does_not_open_over_a_click_elsewhere", crate::new_worktree::a_worktree_does_not_open_over_a_click_elsewhere),
    Test::headless_only("a_worktree_does_not_open_after_a_double_click_under_the_list", crate::new_worktree::a_worktree_does_not_open_after_a_double_click_under_the_list),
    Test::headless_only("a_worktree_is_made_to_its_end_without_its_tab", crate::new_worktree::a_worktree_is_made_to_its_end_without_its_tab),
    Test::headless_only("a_worktree_is_made_to_its_end_after_a_quit", crate::new_worktree::a_worktree_is_made_to_its_end_after_a_quit),
    Test::headless_only("what_git_refuses_is_said", crate::new_worktree::what_git_refuses_is_said),
    Test::headless_only("a_hook_that_failed_is_told_of_in_the_new_tab", crate::new_worktree::a_hook_that_failed_is_told_of_in_the_new_tab),
    Test::headless_only("a_hook_that_failed_is_told_of_where_one_asked_if_that_stays_in_front", crate::new_worktree::a_hook_that_failed_is_told_of_where_one_asked_if_that_stays_in_front),
    Test::headless_only("a_double_click_on_the_button_opens_the_worktree", crate::new_worktree::a_double_click_on_the_button_opens_the_worktree),
    Test::headless_only("no_question_comes_after_something_else_was_typed", crate::new_worktree::no_question_comes_after_something_else_was_typed),
    Test::headless_only("a_changed_main_says_so_whole_in_a_panel_as_wide_as_at_first", branches_panel::a_changed_main_says_so_whole_in_a_panel_as_wide_as_at_first),
    Test::headless_only("a_repository_without_work_says_so", branches_panel::a_repository_without_work_says_so),
    Test::headless_only("a_folder_without_a_repository_says_so", branches_panel::a_folder_without_a_repository_says_so),
    Test::headless_only("the_rows_of_the_work_give_way_in_a_narrow_panel", branches_panel::the_rows_of_the_work_give_way_in_a_narrow_panel),
    Test::headless_only("the_icons_of_the_panels_stand_closer_where_there_is_no_room", branches_panel::the_icons_of_the_panels_stand_closer_where_there_is_no_room),
    Test::headless_only("github_is_asked_only_while_the_panel_is_seen", crate::github::github_is_asked_only_while_the_panel_is_seen),
    Test::headless_only("a_repository_without_a_remote_does_not_start_gh", crate::github::a_repository_without_a_remote_does_not_start_gh),
    Test::headless_only("clean_up_deletes_by_keys_and_undo_brings_back", crate::clean_up::clean_up_deletes_by_keys_and_undo_brings_back),
    Test::headless_only("a_start_goes_on_with_what_was_left_halfway", crate::clean_up::a_start_goes_on_with_what_was_left_halfway),
    Test::headless_only("a_line_of_a_worktree_that_waits_has_try_again_and_no_cross", crate::clean_up::a_line_of_a_worktree_that_waits_has_try_again_and_no_cross),
    Test::headless_only("no_tick_comes_by_itself_while_delete_has_the_keys", crate::clean_up::no_tick_comes_by_itself_while_delete_has_the_keys),
    Test::headless_only("a_click_on_delete_deletes_what_it_said_as_the_pointer_came", crate::clean_up::a_click_on_delete_deletes_what_it_said_as_the_pointer_came),
    Test::headless_only("what_git_left_out_goes_to_the_trash_as_the_line_is_closed", crate::clean_up::what_git_left_out_goes_to_the_trash_as_the_line_is_closed),
    Test::headless_only("a_trash_that_fails_leaves_it_and_says_where_it_is", crate::clean_up::a_trash_that_fails_leaves_it_and_says_where_it_is),
    Test::headless_only("one_that_cannot_come_back_yet_does_once_there_is_room", crate::clean_up::one_that_cannot_come_back_yet_does_once_there_is_room),
    Test::headless_only("a_note_that_cannot_be_read_is_told_of_until_nobody_wants_it", crate::clean_up::a_note_that_cannot_be_read_is_told_of_until_nobody_wants_it),
    Test::headless_only("a_row_that_changes_loses_its_tick_and_says_why", crate::clean_up::a_row_that_changes_loses_its_tick_and_says_why),
    Test::headless_only("a_snapshot_has_the_whole_of_a_change", crate::clean_up::a_snapshot_has_the_whole_of_a_change),
    Test::headless_only("a_shell_that_ends_with_its_tab_takes_no_tick", crate::clean_up::a_shell_that_ends_with_its_tab_takes_no_tick),
    Test::headless_only("text_that_lapce_alone_has_keeps_its_worktree", crate::clean_up::text_that_lapce_alone_has_keeps_its_worktree),
    Test::headless_only("a_folder_that_is_deleted_opens_in_no_window_tab", crate::clean_up::a_folder_that_is_deleted_opens_in_no_window_tab),
    Test::headless_only("a_tick_that_was_taken_does_not_come_back", crate::clean_up::a_tick_that_was_taken_does_not_come_back),
    Test::headless_only("an_undo_goes_on_in_another_window_tab_as_its_own_closes", crate::clean_up::an_undo_goes_on_in_another_window_tab_as_its_own_closes),
    Test::headless_only("a_line_that_nobody_knows_any_more_goes", crate::clean_up::a_line_that_nobody_knows_any_more_goes),
    Test::headless_only("each_window_tab_of_the_repository_shows_the_same_line", crate::clean_up::each_window_tab_of_the_repository_shows_the_same_line),
    Test::headless_only("escape_and_cancel_leave_all_as_it_is", crate::clean_up::escape_and_cancel_leave_all_as_it_is),
    Test::headless_only("an_untouched_list_opens_after_escape", crate::clean_up::an_untouched_list_opens_after_escape),
    Test::headless_only("a_worktree_whose_folder_is_gone_has_no_size", crate::clean_up::a_worktree_whose_folder_is_gone_has_no_size),
    Test::headless_only("what_a_row_has_no_room_for_is_counted", crate::clean_up::what_a_row_has_no_room_for_is_counted),
    Test::headless_only("an_undo_waits_for_a_window_tab_of_its_repository", crate::clean_up::an_undo_waits_for_a_window_tab_of_its_repository),
    Test::headless_only("only_the_first_press_of_delete_counts", crate::clean_up::only_the_first_press_of_delete_counts),
    Test::headless_only("a_folder_that_another_lapce_deletes_opens_in_no_window_tab", crate::clean_up::a_folder_that_another_lapce_deletes_opens_in_no_window_tab),
    Test::headless_only("much_room_is_said_while_the_row_is_closed", crate::clean_up::much_room_is_said_while_the_row_is_closed),
    Test::headless_only("a_branch_that_runs_or_goes_on_cannot_go", crate::clean_up::a_branch_that_runs_or_goes_on_cannot_go),
    Test::headless_only("the_whole_name_is_under_the_pointer", crate::title_name::the_whole_name_is_under_the_pointer),
    Test::headless_only("a_folder_without_a_repository_stands_alone_in_the_title", crate::title_name::a_folder_without_a_repository_stands_alone_in_the_title),
    Test::headless_only("the_title_has_room_for_the_number_at_each_width", crate::title_name::the_title_has_room_for_the_number_at_each_width),
    Test::headless_only("the_title_has_the_pull_request_of_the_branch_with_the_panel_closed", crate::title_name::the_title_has_the_pull_request_of_the_branch_with_the_panel_closed),
    Test::headless_only("a_pull_request_is_in_the_row_of_its_branch", crate::github::a_pull_request_is_in_the_row_of_its_branch),
    Test::headless_only("a_branch_stands_on_the_base_of_its_pull_request", crate::github::a_branch_stands_on_the_base_of_its_pull_request),
    Test::headless_only("the_number_of_a_pull_request_is_never_cut", crate::github::the_number_of_a_pull_request_is_never_cut),
    Test::headless_only("the_menu_of_a_pull_request_has_its_page", crate::github::the_menu_of_a_pull_request_has_its_page),
    Test::headless_only("without_a_login_the_list_is_as_before", crate::github::without_a_login_the_list_is_as_before),
    Test::headless_only("a_sign_in_that_ends_well_closes_its_terminal", crate::github_note::a_sign_in_that_ends_well_closes_its_terminal),
    Test::headless_only("a_sign_in_that_fails_keeps_its_words", crate::github_note::a_sign_in_that_fails_keeps_its_words),
    Test::headless_only("a_sign_in_that_does_not_start_is_begun_again", crate::github_note::a_sign_in_that_does_not_start_is_begun_again),
    Test::headless_only("a_question_that_enter_does_not_answer_has_no_filled_button", crate::github_worktree::a_question_that_enter_does_not_answer_has_no_filled_button),
    Test::headless_only("a_pull_request_gets_a_worktree_once_a_person_says_yes", crate::github_worktree::a_pull_request_gets_a_worktree_once_a_person_says_yes),
    Test::headless_only("a_pull_request_whose_branch_is_here_gets_a_worktree_of_that", crate::github_worktree::a_pull_request_whose_branch_is_here_gets_a_worktree_of_that),
    Test::headless_only("a_fetch_that_fails_is_told_with_a_way_to_sign_in", crate::github_worktree::a_fetch_that_fails_is_told_with_a_way_to_sign_in),
    Test::headless_only("others_are_asked_for_anew_as_the_panel_comes_back", crate::github_note::others_are_asked_for_anew_as_the_panel_comes_back),
    Test::headless_only("trying_again_asks_for_the_rest_too", crate::github_note::trying_again_asks_for_the_rest_too),
    Test::headless_only("the_cross_closes_the_line_for_good", crate::github_note::the_cross_closes_the_line_for_good),
    Test::headless_only("the_line_gives_way_in_a_narrow_panel", crate::github_note::the_line_gives_way_in_a_narrow_panel),
    Test::headless_only("github_that_is_not_reached_is_told_of", crate::github_note::github_that_is_not_reached_is_told_of),
    Test::headless_only("others_are_asked_for_as_one_scrolls", crate::github_note::others_are_asked_for_as_one_scrolls),
    Test::headless_only("a_search_lists_what_matches_and_the_keys_go_on_in_the_field", crate::branch_search::a_search_lists_what_matches_and_the_keys_go_on_in_the_field),
    Test::headless_only("each_way_into_the_search_and_out_of_it", crate::branch_search::each_way_into_the_search_and_out_of_it),
    Test::headless_only("the_heads_are_open_and_counted_under_a_search", crate::branch_search::the_heads_are_open_and_counted_under_a_search),
    Test::headless_only("a_search_asks_for_the_missing_pages_once_it_is_typed", crate::branch_search::a_search_asks_for_the_missing_pages_once_it_is_typed),
    Test::headless_only("a_search_asks_for_nothing_that_nobody_waits_for", crate::branch_search::a_search_asks_for_nothing_that_nobody_waits_for),
    Test::headless_only("a_search_ends_after_ten_pages", crate::branch_search::a_search_ends_after_ten_pages),
    Test::headless_only("a_search_that_does_not_reach_github_says_so", crate::branch_search::a_search_that_does_not_reach_github_says_so),
    Test::headless_only("what_matches_is_in_sight_in_a_narrow_panel", crate::branch_search::what_matches_is_in_sight_in_a_narrow_panel),
    Test::headless_only("a_row_is_opened_while_more_are_looked_for", crate::branch_search::a_row_is_opened_while_more_are_looked_for),
    Test::headless_only("an_input_method_has_the_keys_of_the_search", crate::branch_search::an_input_method_has_the_keys_of_the_search),
    Test::headless_only("a_dot_tells_of_lines_that_came_since_one_looked", crate::work_signs::a_dot_tells_of_lines_that_came_since_one_looked),
    Test::headless_only("what_is_there_as_a_tab_is_left_was_looked_at", crate::work_signs::what_is_there_as_a_tab_is_left_was_looked_at),
    Test::headless_only("space_reviews_work_that_is_not_open", crate::work_signs::space_reviews_work_that_is_not_open),
    Test::headless_only("space_takes_a_box_off_and_u_takes_that_back", crate::work_signs::space_takes_a_box_off_and_u_takes_that_back),
    Test::headless_only("the_last_file_of_a_review_sets_the_box", crate::work_signs::the_last_file_of_a_review_sets_the_box),
    Test::headless_only("a_box_without_a_worktree_outlives_what_git_forgets", crate::work_signs::a_box_without_a_worktree_outlives_what_git_forgets),
    Test::headless_only("a_box_without_a_worktree_holds_where_git_converts_ends", crate::work_signs::a_box_without_a_worktree_holds_where_git_converts_ends),
    Test::headless_only("space_in_a_row_without_lines_says_so_or_does_nothing", crate::work_signs::space_in_a_row_without_lines_says_so_or_does_nothing),
    Test::headless_only("a_box_that_is_taken_off_takes_its_marks_along", crate::work_signs::a_box_that_is_taken_off_takes_its_marks_along),
    Test::headless_only("a_review_that_is_open_marks_what_another_lapce_has_reviewed", crate::work_signs::a_review_that_is_open_marks_what_another_lapce_has_reviewed),
    Test::headless_only("the_signs_stay_whole_at_their_places", crate::work_signs::the_signs_stay_whole_at_their_places),
    Test::headless_only("a_branch_that_is_renamed_keeps_its_box", crate::work_signs::a_branch_that_is_renamed_keeps_its_box),
    Test::headless_only("a_window_that_is_closed_has_nothing_in_front", crate::work_signs::a_window_that_is_closed_has_nothing_in_front),
    Test::headless_only("space_takes_the_dot_and_u_brings_it_back", crate::work_signs::space_takes_the_dot_and_u_brings_it_back),
    Test::headless_only("space_marks_no_lines_that_nobody_has_seen", crate::work_signs::space_marks_no_lines_that_nobody_has_seen),
    Test::headless_only("space_marks_what_was_read_in_the_tab", crate::work_signs::space_marks_what_was_read_in_the_tab),
    Test::headless_only("u_leaves_a_box_whose_marks_were_changed_since", crate::work_signs::u_leaves_a_box_whose_marks_were_changed_since),
    Test::headless_only("u_ends_a_space_whose_marks_are_still_made", crate::work_signs::u_ends_a_space_whose_marks_are_still_made),
    Test::headless_only("a_worktree_on_no_branch_keeps_its_signs", crate::work_signs::a_worktree_on_no_branch_keeps_its_signs),
    Test::headless_only("a_look_at_the_page_of_a_pull_request_takes_its_dot", crate::work_signs::a_look_at_the_page_of_a_pull_request_takes_its_dot),
    Test::headless_only("space_marks_no_lines_that_an_open_review_alone_has", crate::work_signs::space_marks_no_lines_that_an_open_review_alone_has),
    Test::headless_only("space_marks_nothing_of_other_work", crate::work_signs::space_marks_nothing_of_other_work),
    Test::headless_only("space_does_nothing_in_a_merged_row_with_lines", crate::work_signs::space_does_nothing_in_a_merged_row_with_lines),
    Test::headless_only("what_the_other_window_shows_has_no_dot", crate::work_signs::what_the_other_window_shows_has_no_dot),
    Test::headless_only("space_marks_pictures_that_are_not_committed", crate::work_signs::space_marks_pictures_that_are_not_committed),
    Test::headless_only("a_picture_that_was_changed_back_since_is_open", crate::work_signs::a_picture_that_was_changed_back_since_is_open),
    Test::headless_only("a_box_goes_where_a_file_can_have_no_mark", crate::work_signs::a_box_goes_where_a_file_can_have_no_mark),
    Test::headless_only("marks_are_made_of_what_is_kept_last", crate::work_signs::marks_are_made_of_what_is_kept_last),
    Test::headless_only("a_mark_that_is_taken_back_in_a_review_takes_the_box_off", crate::work_signs::a_mark_that_is_taken_back_in_a_review_takes_the_box_off),
    Test::headless_only("a_file_that_is_marked_takes_no_box_off", crate::work_signs::a_file_that_is_marked_takes_no_box_off),
    Test::headless_only("a_space_that_is_held_turns_a_box_once", crate::work_signs::a_space_that_is_held_turns_a_box_once),
    Test::headless_only("lines_that_came_back_since_one_looked_have_a_dot", crate::work_signs::lines_that_came_back_since_one_looked_have_a_dot),
    Test::headless_only("lines_that_only_a_space_has_met_leave_no_dot", crate::work_signs::lines_that_only_a_space_has_met_leave_no_dot),
    Test::headless_only("a_space_whose_marks_are_never_made_leaves_the_next_one", crate::work_signs::a_space_whose_marks_are_never_made_leaves_the_next_one),
    Test::headless_only("space_in_a_newer_row_marks_no_lines_of_before", crate::work_signs::space_in_a_newer_row_marks_no_lines_of_before),
    Test::headless_only("what_one_saves_and_leaves_at_once_has_no_dot", crate::work_signs::what_one_saves_and_leaves_at_once_has_no_dot),
    Test::headless_only("tab_stops_at_the_buttons_between_the_search_and_the_list", crate::branch_search::tab_stops_at_the_buttons_between_the_search_and_the_list),
    Test::headless_only("the_search_tells_its_key_under_the_pointer", crate::branch_search::the_search_tells_its_key_under_the_pointer),
    Test::headless_only("clean_up_gives_the_search_back", crate::branch_search::clean_up_gives_the_search_back),
    Test::headless_only("a_search_asks_for_nothing_while_clean_up_chooses", crate::branch_search::a_search_asks_for_nothing_while_clean_up_chooses),
    Test::headless_only("a_search_asks_for_nothing_behind_another_app", crate::branch_search::a_search_asks_for_nothing_behind_another_app),
    Test::headless_only("pull_requests_of_others_are_listed_without_own_work", crate::branch_search::pull_requests_of_others_are_listed_without_own_work),
    Test::headless_only("merged_work_that_becomes_the_windows_is_counted_still", crate::branch_search::merged_work_that_becomes_the_windows_is_counted_still),
    Test::headless_only("the_order_stands_still_under_a_search", crate::branch_search::the_order_stands_still_under_a_search),
    Test::headless_only("the_row_of_the_search_is_brought_in_sight", crate::branch_search::the_row_of_the_search_is_brought_in_sight),
    Test::headless_only("a_folder_of_a_repository_without_github_has_no_line", crate::github_note::a_folder_of_a_repository_without_github_has_no_line),
    Test::headless_only("the_work_is_looked_for_only_while_it_is_seen", branches_panel::the_work_is_looked_for_only_while_it_is_seen),
    Test::headless_only("the_work_has_the_base_of_review_and_its_times_go_on", branches_panel::the_work_has_the_base_of_review_and_its_times_go_on),
    Test::headless_only("a_worktree_comes_to_the_front_in_a_tab_on_a_folder_within", branches_panel::a_worktree_comes_to_the_front_in_a_tab_on_a_folder_within),
    Test::headless_only("the_panel_lists_what_a_branch_changes", review_panel::the_panel_lists_what_a_branch_changes),
    Test::headless_only("a_base_is_chosen_and_there_again_after_a_restart", review_panel::a_base_is_chosen_and_there_again_after_a_restart),
    Test::headless_only("a_branch_with_the_name_of_a_tag_can_be_chosen", review_panel::a_branch_with_the_name_of_a_tag_can_be_chosen),
    Test::headless_only("a_click_on_a_row_opens_its_diff_and_marks_the_row", review_panel::a_click_on_a_row_opens_its_diff_and_marks_the_row),
    Test::headless_only("the_next_and_the_previous_file_open_from_the_active_one", review_panel::the_next_and_the_previous_file_open_from_the_active_one),
    Test::headless_only("a_step_ends_where_there_is_no_list", review_panel::a_step_ends_where_there_is_no_list),
    Test::headless_only("open_diffs_go_along_when_the_commit_moves", review_panel::open_diffs_go_along_when_the_commit_moves),
    Test::headless_only("an_open_diff_follows_the_choice_and_a_restart", review_panel::an_open_diff_follows_the_choice_and_a_restart),
    Test::headless_only("nothing_is_compared_while_the_panel_is_hidden", review_panel::nothing_is_compared_while_the_panel_is_hidden),
    Test::headless_only("a_saved_order_of_the_panels_gets_the_review", review_panel::a_saved_order_of_the_panels_gets_the_review),
    Test::headless_only("the_panel_says_why_there_is_no_list", review_panel::the_panel_says_why_there_is_no_list),
    Test::headless_only("only_the_rows_in_view_are_made", review_panel::only_the_rows_in_view_are_made),
    Test::headless_only("a_file_that_a_sparse_checkout_leaves_out_shows_its_text", review_panel::a_file_that_a_sparse_checkout_leaves_out_shows_its_text),
    Test::headless_only("a_row_and_the_head_give_way_in_order_in_a_narrow_panel", review_panel::a_row_and_the_head_give_way_in_order_in_a_narrow_panel),
    Test::headless_only("the_hover_on_a_name_tells_its_path_and_the_counts_left_out", review_panel::the_hover_on_a_name_tells_its_path_and_the_counts_left_out),
    Test::headless_only("the_list_stays_where_it_was_scrolled_to", review_panel::the_list_stays_where_it_was_scrolled_to),
    Test::headless_only("an_old_text_goes_from_one_that_cannot_be_read_to_one_that_can", review_panel::an_old_text_goes_from_one_that_cannot_be_read_to_one_that_can),
    Test::headless_only("a_key_takes_the_focus_to_the_panel_and_then_hides_it", review_panel::a_key_takes_the_focus_to_the_panel_and_then_hides_it),
    Test::headless_only("a_step_waits_for_the_list_and_ends_with_the_review", review_panel::a_step_waits_for_the_list_and_ends_with_the_review),
    Test::headless_only("a_click_on_an_entry_of_a_settings_list_picks_it", settings_list::a_click_on_an_entry_of_a_settings_list_picks_it),
    Test::headless_only("a_click_on_a_group_without_a_match_scrolls_nowhere", crate::settings_list::a_click_on_a_group_without_a_match_scrolls_nowhere),
    Test::headless_only("a_search_of_the_settings_shows_the_titles_of_its_matches_alone", crate::settings_list::a_search_of_the_settings_shows_the_titles_of_its_matches_alone),
    Test::headless_only("an_entry_of_the_close_buttons_list_is_picked", settings_list::an_entry_of_the_close_buttons_list_is_picked),
    Test::headless_only("a_press_on_an_entry_let_go_elsewhere_picks_nothing", settings_list::a_press_on_an_entry_let_go_elsewhere_picks_nothing),
    Test::headless_only("the_keys_pick_an_entry_of_a_settings_list", settings_list::the_keys_pick_an_entry_of_a_settings_list),
    Test::headless_only("escape_closes_a_settings_list_without_a_change", settings_list::escape_closes_a_settings_list_without_a_change),
    Test::headless_only("a_long_settings_list_shows_what_is_marked", settings_list::a_long_settings_list_shows_what_is_marked),
    Test::headless_only("the_box_of_a_settings_list_follows_the_file", settings_list::the_box_of_a_settings_list_follows_the_file),
    Test::headless_only("a_page_scrolled_under_a_settings_list_leaves_the_focus_on_its_box", settings_list::a_page_scrolled_under_a_settings_list_leaves_the_focus_on_its_box),
    Test::headless_only("the_list_goes_with_the_base_it_is_of", review_panel::the_list_goes_with_the_base_it_is_of),
    Test::headless_only("the_folders_of_a_folder_come_before_its_files", review_panel::the_folders_of_a_folder_come_before_its_files),
    Test::headless_only("the_steps_go_through_files_beside_the_workspace", review_panel::the_steps_go_through_files_beside_the_workspace),
    Test::headless_only("open_files_are_read_again_as_others_open", crate::told_of_changes::open_files_are_read_again_as_others_open),
    #[cfg(unix)]
    Test::headless_only("comments_go_to_an_agent_and_ctrl_backtick_leads_back", crate::send_comments::comments_go_to_an_agent_and_ctrl_backtick_leads_back),
    #[cfg(unix)]
    Test::headless_only("a_shell_gets_none_of_the_comments", crate::send_comments::a_shell_gets_none_of_the_comments),
    #[cfg(unix)]
    Test::headless_only("the_way_back_ends_a_maximized_terminal", crate::send_comments::the_way_back_ends_a_maximized_terminal),
    #[cfg(unix)]
    Test::headless_only("a_terminal_that_gets_none_is_dim_and_last_and_passed_over", crate::send_comments::a_terminal_that_gets_none_is_dim_and_last_and_passed_over),
    #[cfg(unix)]
    Test::headless_only("the_button_and_its_menu_tell_where_the_comments_go", crate::send_comments::the_button_and_its_menu_tell_where_the_comments_go),
    #[cfg(unix)]
    Test::headless_only("a_terminal_that_does_not_answer_in_time_is_not_waited_for", crate::send_comments::a_terminal_that_does_not_answer_in_time_is_not_waited_for),
    #[cfg(unix)]
    Test::headless_only("a_window_tab_closes_while_it_looks_for_a_terminal", crate::send_comments::a_window_tab_closes_while_it_looks_for_a_terminal),
    #[cfg(unix)]
    Test::headless_only("a_window_tab_closes_while_its_comments_are_pasted", crate::send_comments::a_window_tab_closes_while_its_comments_are_pasted),
    #[cfg(unix)]
    Test::headless_only("a_window_closes_while_it_looks_for_a_terminal", crate::send_comments::a_window_closes_while_it_looks_for_a_terminal),
    #[cfg(unix)]
    Test::headless_only("a_window_closes_while_its_comments_are_pasted", crate::send_comments::a_window_closes_while_its_comments_are_pasted),
    #[cfg(unix)]
    Test::headless_only("the_tab_of_the_terminal_closes_while_it_gets_the_comments", crate::send_comments::the_tab_of_the_terminal_closes_while_it_gets_the_comments),
    #[cfg(unix)]
    Test::headless_only("a_proxy_that_does_not_answer_holds_up_no_other_terminal", crate::send_comments::a_proxy_that_does_not_answer_holds_up_no_other_terminal),
    #[cfg(unix)]
    Test::headless_only("a_split_closes_while_it_gets_the_comments", crate::send_comments::a_split_closes_while_it_gets_the_comments),
    #[cfg(unix)]
    Test::headless_only("the_comments_of_another_branch_are_asked_for", crate::send_comments::the_comments_of_another_branch_are_asked_for),
    #[cfg(unix)]
    Test::headless_only("a_comment_that_is_changed_on_the_way_is_new_again", crate::send_comments::a_comment_that_is_changed_on_the_way_is_new_again),
    #[cfg(unix)]
    Test::headless_only("a_terminal_that_was_left_for_another_leads_back_no_more", crate::send_comments::a_terminal_that_was_left_for_another_leads_back_no_more),
    #[cfg(unix)]
    Test::headless_only("a_terminal_whose_window_was_left_leads_back_no_more", crate::send_comments::a_terminal_whose_window_was_left_leads_back_no_more),
    #[cfg(unix)]
    Test::headless_only("another_agent_in_the_chosen_terminal_is_asked_for", crate::send_comments::another_agent_in_the_chosen_terminal_is_asked_for),
    #[cfg(unix)]
    Test::headless_only("an_agent_that_takes_pastes_no_longer_gets_none", crate::send_comments::an_agent_that_takes_pastes_no_longer_gets_none),
    #[cfg(unix)]
    Test::headless_only("the_row_that_the_keys_are_at_stays_at_its_terminal", crate::send_comments::the_row_that_the_keys_are_at_stays_at_its_terminal),
    #[cfg(unix)]
    Test::headless_only("a_shell_where_the_agent_was_has_another_agent_asked_for", crate::send_comments::a_shell_where_the_agent_was_has_another_agent_asked_for),
    #[cfg(unix)]
    Test::headless_only("what_ends_on_the_clipboard_leaves_the_comments_new", crate::send_comments::what_ends_on_the_clipboard_leaves_the_comments_new),
    #[cfg(unix)]
    Test::headless_only("a_late_answer_leaves_the_keys_to_another_program", crate::send_comments::a_late_answer_leaves_the_keys_to_another_program),
    #[cfg(unix)]
    Test::headless_only("a_late_answer_brings_the_terminal_to_the_front", crate::send_comments::a_late_answer_brings_the_terminal_to_the_front),
    #[cfg(unix)]
    Test::headless_only("a_late_answer_takes_no_keys_from_a_box", crate::send_comments::a_late_answer_takes_no_keys_from_a_box),
    #[cfg(unix)]
    Test::headless_only("a_late_answer_takes_no_keys_from_another_file", crate::send_comments::a_late_answer_takes_no_keys_from_another_file),
    #[cfg(unix)]
    Test::headless_only("a_late_answer_takes_no_keys_from_another_terminal", crate::send_comments::a_late_answer_takes_no_keys_from_another_terminal),
    #[cfg(unix)]
    Test::headless_only("a_late_answer_takes_no_keys_from_a_dialog", crate::send_comments::a_late_answer_takes_no_keys_from_a_dialog),
    #[cfg(unix)]
    Test::headless_only("a_late_answer_takes_no_keys_from_the_find_bar", crate::send_comments::a_late_answer_takes_no_keys_from_the_find_bar),
    #[cfg(unix)]
    Test::headless_only("a_late_answer_in_a_window_behind_is_told_in_the_one_in_front", crate::send_comments::a_late_answer_in_a_window_behind_is_told_in_the_one_in_front),
    #[cfg(unix)]
    Test::headless_only("a_late_answer_takes_no_keys_from_a_text_that_is_typed_in", crate::send_comments::a_late_answer_takes_no_keys_from_a_text_that_is_typed_in),
    #[cfg(unix)]
    Test::headless_only("a_late_answer_leads_there_though_the_file_is_written", crate::send_comments::a_late_answer_leads_there_though_the_file_is_written),
    #[cfg(unix)]
    Test::headless_only("a_late_answer_takes_no_keys_from_another_window_tab", crate::send_comments::a_late_answer_takes_no_keys_from_another_window_tab),
    #[cfg(unix)]
    Test::headless_only("the_words_are_of_the_terminal_that_the_last_went_to", crate::send_comments::the_words_are_of_the_terminal_that_the_last_went_to),
    #[cfg(unix)]
    Test::headless_only("what_was_only_copied_was_not_sent", crate::send_comments::what_was_only_copied_was_not_sent),
    #[cfg(unix)]
    Test::headless_only("without_a_terminal_the_button_copies", crate::send_comments::without_a_terminal_the_button_copies),
    #[cfg(unix)]
    Test::headless_only("a_terminal_of_another_window_tab_comes_to_the_front", crate::send_comments::a_terminal_of_another_window_tab_comes_to_the_front),
    #[cfg(unix)]
    Test::headless_only("a_terminal_that_was_left_leads_back_no_more", crate::send_comments::a_terminal_that_was_left_leads_back_no_more),
    #[cfg(unix)]
    Test::headless_only("each_window_sends_to_the_terminal_of_the_work", crate::send_comments::each_window_sends_to_the_terminal_of_the_work),
    #[cfg(unix)]
    Test::headless_only("a_second_send_while_one_is_on_its_way_does_nothing", crate::send_comments::a_second_send_while_one_is_on_its_way_does_nothing),
    Test::headless_only("the_list_tells_what_became_of_each_comment", crate::comment_list::the_list_tells_what_became_of_each_comment),
    Test::headless_only("the_menu_counts_the_comments_as_they_come_and_go", crate::comment_list::the_menu_counts_the_comments_as_they_come_and_go),
    Test::headless_only("the_line_of_a_comment_is_whole_in_a_narrow_panel", crate::comment_list::the_line_of_a_comment_is_whole_in_a_narrow_panel),
    Test::headless_only("the_number_of_comments_has_a_sign_where_its_words_do_not_fit", crate::comment_list::the_number_of_comments_has_a_sign_where_its_words_do_not_fit),
    Test::headless_only("five_rows_and_a_half_are_in_sight", crate::comment_list::five_rows_and_a_half_are_in_sight),
    Test::headless_only("the_text_names_files_from_the_root_of_the_repository", crate::comment_list::the_text_names_files_from_the_root_of_the_repository),
    Test::headless_only("comments_are_copied_with_the_panel_out_of_sight", crate::comment_list::comments_are_copied_with_the_panel_out_of_sight),
    Test::headless_only("a_letter_runs_the_row_of_its_comment_alone", crate::comment_list::a_letter_runs_the_row_of_its_comment_alone),
    Test::headless_only("a_copy_without_numbers_says_so_and_ends_with_its_window", crate::comment_list::a_copy_without_numbers_says_so_and_ends_with_its_window),
    Test::headless_only("the_list_goes_by_the_text_that_is_not_saved", crate::comment_list::the_list_goes_by_the_text_that_is_not_saved),
    Test::headless_only("the_list_goes_to_a_line_of_a_file_that_is_not_open", crate::comment_list::the_list_goes_to_a_line_of_a_file_that_is_not_open),
    Test::headless_only("a_bar_tells_the_row_that_the_keys_are_at", crate::comment_list::a_bar_tells_the_row_that_the_keys_are_at),
    Test::headless_only("a_removed_line_is_told_as_another_after_a_commit", crate::comment_list::a_removed_line_is_told_as_another_after_a_commit),
    Test::headless_only("shift_c_goes_on_where_comments_cannot_be_saved", crate::comment_list::shift_c_goes_on_where_comments_cannot_be_saved),
    Test::headless_only("the_only_comment_is_deleted_and_brought_back_in_the_panel", crate::comment_list::the_only_comment_is_deleted_and_brought_back_in_the_panel),
    Test::headless_only("u_goes_to_the_comment_that_it_brings_back", crate::comment_list::u_goes_to_the_comment_that_it_brings_back),
    Test::headless_only("u_goes_to_a_comment_whose_line_has_moved", crate::comment_list::u_goes_to_a_comment_whose_line_has_moved),
    Test::headless_only("u_brings_a_comment_back_whose_file_is_gone", crate::comment_list::u_brings_a_comment_back_whose_file_is_gone),
    Test::headless_only("u_in_the_list_of_files_goes_to_the_row_of_a_comment", crate::comment_list::u_in_the_list_of_files_goes_to_the_row_of_a_comment),
    Test::headless_only("an_act_behind_u_stays_where_it_is", crate::comment_list::an_act_behind_u_stays_where_it_is),
    Test::headless_only("a_comment_whose_file_is_gone_is_passed_over", crate::comment_list::a_comment_whose_file_is_gone_is_passed_over),
    Test::headless_only("a_comment_on_a_removed_line_of_a_gone_file_is_passed_over", crate::comment_list::a_comment_on_a_removed_line_of_a_gone_file_is_passed_over),
    Test::headless_only("a_removed_line_that_the_base_has_no_file_for_is_gone", crate::comment_list::a_removed_line_that_the_base_has_no_file_for_is_gone),
    Test::headless_only("the_list_has_its_keys", crate::comment_list::the_list_has_its_keys),
    Test::headless_only("shift_c_goes_through_all_comments", crate::comment_list::shift_c_goes_through_all_comments),
    Test::headless_only("a_comment_is_kept_over_a_restart_with_its_text", crate::review_comments::a_comment_is_kept_over_a_restart_with_its_text),
    Test::headless_only("a_comment_goes_along_from_the_base_to_the_branch_made_of_it", crate::review_comments::a_comment_goes_along_from_the_base_to_the_branch_made_of_it),
    Test::headless_only("the_text_of_a_file_with_a_comment_is_told_of", crate::review_comments::the_text_of_a_file_with_a_comment_is_told_of),
    Test::headless_only("windows_on_one_piece_of_work_have_one_state", crate::review_comments::windows_on_one_piece_of_work_have_one_state),
    Test::headless_only("many_comments_are_found_beside_the_drawing_and_none_for_a_text_before", crate::review_comments::many_comments_are_found_beside_the_drawing_and_none_for_a_text_before),
    Test::headless_only("a_machine_whose_clock_is_behind_has_its_comments_go_along", crate::review_comments::a_machine_whose_clock_is_behind_has_its_comments_go_along),
    Test::headless_only("what_is_typed_while_the_disk_answers_stays", crate::review_comments::what_is_typed_while_the_disk_answers_stays),
    Test::headless_only("a_letter_runs_what_shows_its_comment", crate::review_comments::a_letter_runs_what_shows_its_comment),
    Test::headless_only("work_that_is_told_again_with_what_it_came_from_gets_its_comments", crate::review_comments::work_that_is_told_again_with_what_it_came_from_gets_its_comments),
    Test::headless_only("a_marked_file_is_so_after_a_restart_and_with_the_next_work_of_an_agent", crate::marks::a_marked_file_is_so_after_a_restart_and_with_the_next_work_of_an_agent),
    Test::headless_only("a_mark_that_was_made_just_before_a_quit_is_kept", crate::marks::a_mark_that_was_made_just_before_a_quit_is_kept),
    Test::headless_only("a_file_that_is_another_than_the_list_was_told_is_not_marked", crate::marks::a_file_that_is_another_than_the_list_was_told_is_not_marked),
    Test::headless_only("a_click_on_the_box_for_all_leaves_the_keys_in_the_list", crate::marks_in_the_list::a_click_on_the_box_for_all_leaves_the_keys_in_the_list),
    Test::headless_only("a_key_that_is_held_turns_the_box_for_all_once", crate::marks_in_the_list::a_key_that_is_held_turns_the_box_for_all_once),
    Test::headless_only("all_cannot_be_marked_without_a_list", crate::marks_in_the_list::all_cannot_be_marked_without_a_list),
    Test::headless_only("marking_many_files_is_told_of_after_a_second", crate::marks_in_the_list::marking_many_files_is_told_of_after_a_second),
    Test::headless_only("the_number_of_reviewed_files_is_never_cut", crate::marks_in_the_list::the_number_of_reviewed_files_is_never_cut),
    Test::headless_only("space_marks_the_file_that_the_keys_are_at", crate::marks_in_the_list::space_marks_the_file_that_the_keys_are_at),
    Test::headless_only("the_first_file_that_is_not_reviewed_is_shown_with_the_keys_on_its_row", crate::marks_in_the_list::the_first_file_that_is_not_reviewed_is_shown_with_the_keys_on_its_row),
    Test::headless_only("the_first_file_waits_till_it_is_known_and_for_no_person", crate::marks_in_the_list::the_first_file_waits_till_it_is_known_and_for_no_person),
    Test::headless_only("u_in_the_list_goes_to_the_file_whose_mark_it_takes_back", crate::marks_in_the_list::u_in_the_list_goes_to_the_file_whose_mark_it_takes_back),
    Test::headless_only("space_marks_the_row_of_the_keys_with_another_file_open", crate::marks_in_the_list::space_marks_the_row_of_the_keys_with_another_file_open),
    Test::headless_only("all_of_320_files_are_marked", crate::marks_in_the_list::all_of_320_files_are_marked),
    Test::headless_only("a_row_tells_of_a_file_that_is_reviewed_in_part", crate::marks_in_the_list::a_row_tells_of_a_file_that_is_reviewed_in_part),
    Test::headless_only("the_box_in_the_head_marks_all_files", crate::marks_in_the_list::the_box_in_the_head_marks_all_files),
    Test::headless_only("a_file_that_changes_as_all_are_marked_is_not", crate::marks_in_the_list::a_file_that_changes_as_all_are_marked_is_not),
    Test::headless_only("the_menu_of_a_row_opens_and_marks_it", crate::marks_in_the_list::the_menu_of_a_row_opens_and_marks_it),
    Test::headless_only("tab_goes_through_the_head_to_the_files", crate::marks_in_the_list::tab_goes_through_the_head_to_the_files),
    Test::headless_only("the_keys_go_through_the_folders_and_the_files", crate::review_tree::the_keys_go_through_the_folders_and_the_files),
    Test::headless_only("a_click_closes_a_folder_and_brings_the_keys_there", crate::review_tree::a_click_closes_a_folder_and_brings_the_keys_there),
    Test::headless_only("space_marks_a_folder", crate::review_tree::space_marks_a_folder),
    Test::headless_only("space_on_a_folder_leaves_the_file_that_had_its_name", crate::review_tree::space_on_a_folder_leaves_the_file_that_had_its_name),
    Test::headless_only("a_file_that_the_keys_are_brought_to_has_its_folder_open", crate::review_tree::a_file_that_the_keys_are_brought_to_has_its_folder_open),
    Test::headless_only("what_leads_into_a_closed_folder_opens_it", crate::review_tree::what_leads_into_a_closed_folder_opens_it),
    Test::headless_only("the_number_at_a_folder_goes_through_the_comments_in_it", crate::review_tree::the_number_at_a_folder_goes_through_the_comments_in_it),
    Test::headless_only("a_tab_that_comes_to_the_front_brings_the_keys_and_opens_no_folder", crate::review_tree::a_tab_that_comes_to_the_front_brings_the_keys_and_opens_no_folder),
    Test::headless_only("the_keys_stay_at_their_row_as_files_come_and_go", crate::review_tree::the_keys_stay_at_their_row_as_files_come_and_go),
    Test::headless_only("a_folder_counts_the_files_that_come", crate::review_tree::a_folder_counts_the_files_that_come),
    Test::headless_only("keys_that_are_held_are_not_brought_back", crate::review_tree::keys_that_are_held_are_not_brought_back),
    Test::headless_only("folders_in_folders_are_left_and_opened", crate::review_tree::folders_in_folders_are_left_and_opened),
    Test::headless_only("the_button_changes_the_rows_and_leaves_the_keys", crate::review_tree::the_button_changes_the_rows_and_leaves_the_keys),
    Test::headless_only("a_folder_after_a_file_keeps_the_keys", crate::review_tree::a_folder_after_a_file_keeps_the_keys),
    Test::headless_only("the_list_stays_scrolled_as_files_come", crate::review_tree::the_list_stays_scrolled_as_files_come),
    Test::headless_only("the_view_and_the_closed_folders_are_there_after_a_restart", crate::review_tree::the_view_and_the_closed_folders_are_there_after_a_restart),
    Test::headless_only("a_folder_that_is_a_repository_has_the_keys_and_opens_nothing", crate::review_tree::a_folder_that_is_a_repository_has_the_keys_and_opens_nothing),
    Test::headless_only("the_parts_of_a_folder_stand_under_those_of_its_files", crate::review_tree::the_parts_of_a_folder_stand_under_those_of_its_files),
    Test::headless_only("an_act_is_taken_back_where_its_marks_still_are", crate::marks::an_act_is_taken_back_where_its_marks_still_are),
    Test::headless_only("an_act_is_taken_back_after_its_file_was_renamed", crate::marks::an_act_is_taken_back_after_its_file_was_renamed),
    Test::headless_only("a_file_that_is_deleted_while_it_is_open_can_be_marked", crate::marks::a_file_that_is_deleted_while_it_is_open_can_be_marked),
    Test::headless_only("a_file_that_two_lapces_have_marked_by_halves_is_reviewed", crate::marks::a_file_that_two_lapces_have_marked_by_halves_is_reviewed),
    Test::headless_only("a_file_that_is_renamed_twice_keeps_its_marks", crate::marks::a_file_that_is_renamed_twice_keeps_its_marks),
    Test::headless_only("a_renamed_file_keeps_its_marks", crate::marks::a_renamed_file_keeps_its_marks),
    Test::headless_only("an_open_file_with_an_unsaved_line_is_not_all_reviewed", crate::marks::an_open_file_with_an_unsaved_line_is_not_all_reviewed),
    Test::headless_only("an_open_file_is_judged_by_the_base_as_it_goes_on", crate::marks::an_open_file_is_judged_by_the_base_as_it_goes_on),
    Test::headless_only("a_file_that_was_just_renamed_can_get_more_marks_or_lose_them", crate::marks::a_file_that_was_just_renamed_can_get_more_marks_or_lose_them),
    Test::headless_only("a_repository_and_a_file_that_is_left_out_can_be_marked", crate::marks::a_repository_and_a_file_that_is_left_out_can_be_marked),
    Test::headless_only("marks_go_with_the_work_and_stay_over_a_commit", crate::marks::marks_go_with_the_work_and_stay_over_a_commit),
    Test::headless_only("lines_are_marked_in_the_texts_that_were_shown", crate::marks::lines_are_marked_in_the_texts_that_were_shown),
    Test::headless_only("a_text_has_the_id_that_the_list_tells", crate::marks::a_text_has_the_id_that_the_list_tells),
    Test::headless_only("no_command_edits_a_file_in_review", crate::review_on::no_command_edits_a_file_in_review),
    Test::headless_only("no_command_edits_a_difference_in_review", crate::review_on::no_command_edits_a_difference_in_review),
    Test::headless_only("no_command_edits_an_unsaved_file_in_review", crate::review_on::no_command_edits_an_unsaved_file_in_review),
    Test::headless_only("a_key_that_would_edit_brings_a_note_that_turns_review_off", crate::review_on::a_key_that_would_edit_brings_a_note_that_turns_review_off),
    Test::headless_only("a_click_takes_the_note_away", crate::review_on::a_click_takes_the_note_away),
    Test::headless_only("the_button_brings_the_panel_before_back_and_a_key_in_an_editor_does_not", crate::review_on::the_button_brings_the_panel_before_back_and_a_key_in_an_editor_does_not),
    Test::headless_only("there_is_no_review_without_a_repository", crate::review_on::there_is_no_review_without_a_repository),
    Test::headless_only("review_is_on_again_after_a_restart_with_the_panel_before", crate::review_on::review_is_on_again_after_a_restart_with_the_panel_before),
    Test::headless_only("each_window_tab_has_its_own_review", crate::review_on::each_window_tab_has_its_own_review),
    Test::headless_only("the_base_is_asked_for_while_review_is_on", crate::review_on::the_base_is_asked_for_while_review_is_on),
    Test::headless_only("fields_can_be_typed_in_while_review_is_on", crate::review_on::fields_can_be_typed_in_while_review_is_on),
    Test::headless_only("what_another_program_writes_comes_in_while_review_is_on", crate::review_on::what_another_program_writes_comes_in_while_review_is_on),
    Test::headless_only("a_save_in_review_writes_the_text_as_it_is", crate::review_on::a_save_in_review_writes_the_text_as_it_is),
    Test::headless_only("a_save_in_review_leaves_the_line_endings_unlike", crate::review_on::a_save_in_review_leaves_the_line_endings_unlike),
    Test::headless_only("an_autosave_in_review_writes_the_text_as_it_is", crate::review_on::an_autosave_in_review_writes_the_text_as_it_is),
    Test::headless_only("a_format_asked_for_before_review_changes_nothing", crate::review_on::a_format_asked_for_before_review_changes_nothing),
    Test::headless_only("no_command_of_the_window_changes_a_file_in_review", crate::review_on::no_command_of_the_window_changes_a_file_in_review),
    Test::headless_only("an_edit_of_a_language_server_opens_no_file_in_review", crate::review_on::an_edit_of_a_language_server_opens_no_file_in_review),
    Test::headless_only("what_would_change_a_file_is_grey_in_review", crate::review_on::what_would_change_a_file_is_grey_in_review),
    Test::headless_only("a_deleted_file_says_why_it_takes_no_edit", crate::review_on::a_deleted_file_says_why_it_takes_no_edit),
    Test::headless_only("a_file_left_out_of_the_disk_says_why_it_takes_no_edit_in_review", crate::review_on::a_file_left_out_of_the_disk_says_why_it_takes_no_edit_in_review),
    Test::headless_only("the_old_text_says_why_it_takes_no_edit_in_review", crate::review_on::the_old_text_says_why_it_takes_no_edit_in_review),
    Test::headless_only("a_file_that_is_no_text_brings_no_note", crate::review_on::a_file_that_is_no_text_brings_no_note),
    Test::headless_only("a_deleted_file_with_unsaved_text_can_be_typed_in", crate::review_on::a_deleted_file_with_unsaved_text_can_be_typed_in),
    Test::headless_only("a_file_beside_another_one_can_be_begun", crate::review_on::a_file_beside_another_one_can_be_begun),
    Test::headless_only("the_buttons_that_replace_are_grey_in_review", crate::review_on::the_buttons_that_replace_are_grey_in_review),
    Test::headless_only("a_new_file_is_grey_in_the_palette_in_review", crate::review_on::a_new_file_is_grey_in_the_palette_in_review),
    Test::headless_only("the_matched_letters_of_a_new_file_are_grey_too_in_review", crate::review_on::the_matched_letters_of_a_new_file_are_grey_too_in_review),
    Test::headless_only("vims_keys_bring_the_note_and_stay_in_normal_mode", crate::review_on::vims_keys_bring_the_note_and_stay_in_normal_mode),
    Test::headless_only("a_commit_is_made_while_review_is_on", crate::review_on::a_commit_is_made_while_review_is_on),
    Test::headless_only("an_untitled_file_is_saved_while_review_is_on", crate::review_on::an_untitled_file_is_saved_while_review_is_on),
    Test::headless_only("a_setting_can_be_typed_while_review_is_on", crate::review_on::a_setting_can_be_typed_while_review_is_on),
    Test::headless_only("turning_review_on_ends_what_would_edit", crate::review_on::turning_review_on_ends_what_would_edit),
    Test::headless_only("a_command_that_would_edit_beside_the_text_says_so_in_one_box", crate::review_on::a_command_that_would_edit_beside_the_text_says_so_in_one_box),
    Test::headless_only("a_line_ending_chosen_from_an_open_list_is_refused_in_review", crate::review_on::a_line_ending_chosen_from_an_open_list_is_refused_in_review),
    Test::headless_only("no_run_toml_is_filled_in_review", crate::review_on::no_run_toml_is_filled_in_review),
    Test::headless_only("there_is_no_light_bulb_in_review", crate::review_on::there_is_no_light_bulb_in_review),
    Test::headless_only("text_that_an_ime_composes_brings_the_note", crate::review_on::text_that_an_ime_composes_brings_the_note),
    Test::headless_only("an_input_method_is_off_in_an_editor_in_review_and_on_in_a_field", crate::review_on::an_input_method_is_off_in_an_editor_in_review_and_on_in_a_field),
    Test::headless_only("an_input_method_is_on_in_a_terminal_in_review", crate::review_on::an_input_method_is_on_in_a_terminal_in_review),
    Test::headless_only("an_input_method_is_off_in_old_text", crate::review_on::an_input_method_is_off_in_old_text),
    Test::headless_only("an_input_method_is_off_in_a_deleted_file_until_it_is_back", crate::review_on::an_input_method_is_off_in_a_deleted_file_until_it_is_back),
    Test::headless_only("the_menu_of_a_changed_file_discards_nothing_in_review", crate::review_on::the_menu_of_a_changed_file_discards_nothing_in_review),
    Test::headless_only("the_focus_goes_to_the_editors_when_its_panel_closes", crate::review_on::the_focus_goes_to_the_editors_when_its_panel_closes),
    Test::headless_only("review_has_the_keys_of_the_panel_that_it_covers", crate::review_on::review_has_the_keys_of_the_panel_that_it_covers),
    Test::headless_only("the_status_bar_tells_the_place_in_the_old_text", crate::review_on::the_status_bar_tells_the_place_in_the_old_text),
    Test::headless_only("an_emptied_file_can_be_typed_in_beside_its_old_text", crate::review_on::an_emptied_file_can_be_typed_in_beside_its_old_text),
    Test::headless_only("a_letter_does_the_same_with_and_without_modal_editing", crate::review_keys::a_letter_does_the_same_with_and_without_modal_editing),
    Test::headless_only("v_selects_until_it_is_over", crate::review_keys::v_selects_until_it_is_over),
    Test::headless_only("a_key_that_types_nothing_does_what_it_does_without_review", crate::review_keys::a_key_that_types_nothing_does_what_it_does_without_review),
    Test::headless_only("a_letter_goes_on_from_a_selection_of_the_arrows", crate::review_keys::a_letter_goes_on_from_a_selection_of_the_arrows),
    Test::headless_only("y_copies_to_the_clipboard_without_modal_editing", crate::review_keys::y_copies_to_the_clipboard_without_modal_editing),
    Test::headless_only("a_letter_does_something_with_several_selections_too", crate::review_keys::a_letter_does_something_with_several_selections_too),
    Test::headless_only("the_other_keys_of_a_person_hold_in_review", crate::review_keys::the_other_keys_of_a_person_hold_in_review),
    Test::headless_only("shift_j_and_k_go_from_change_to_change_and_into_the_next_file", crate::review_keys::shift_j_and_k_go_from_change_to_change_and_into_the_next_file),
    Test::headless_only("a_press_while_a_difference_loads_passes_no_change", crate::review_keys::a_press_while_a_difference_loads_passes_no_change),
    Test::headless_only("the_last_change_of_a_file_is_shown_when_its_old_text_comes_late", crate::review_keys::the_last_change_of_a_file_is_shown_when_its_old_text_comes_late),
    Test::headless_only("a_file_entered_backwards_begins_with_its_hidden_lines", crate::review_keys::a_file_entered_backwards_begins_with_its_hidden_lines),
    Test::headless_only("a_press_before_the_old_text_is_there_passes_no_change", crate::review_keys::a_press_before_the_old_text_is_there_passes_no_change),
    Test::headless_only("the_next_change_goes_on_from_a_file_that_cannot_be_compared", crate::review_keys::the_next_change_goes_on_from_a_file_that_cannot_be_compared),
    Test::headless_only("a_bracket_and_c_go_from_change_to_change_and_into_the_next_file", crate::review_keys::a_bracket_and_c_go_from_change_to_change_and_into_the_next_file),
    Test::headless_only("a_bracket_typed_with_altgr_or_option_goes_to_the_next_change", crate::review_keys::a_bracket_typed_with_altgr_or_option_goes_to_the_next_change),
    Test::headless_only("the_note_has_a_button_into_the_next_file", crate::review_keys::the_note_has_a_button_into_the_next_file),
    Test::headless_only("the_next_change_from_a_file_is_in_its_difference_or_the_next_one", crate::review_keys::the_next_change_from_a_file_is_in_its_difference_or_the_next_one),
    Test::headless_only("tab_goes_to_the_other_side", crate::review_keys::tab_goes_to_the_other_side),
    Test::headless_only("a_letter_out_of_a_file_does_what_it_does_without_review", crate::review_keys::a_letter_out_of_a_file_does_what_it_does_without_review),
    Test::headless_only("the_keys_of_vims_modes_are_listed_with_modal_editing_alone", crate::review_keys::the_keys_of_vims_modes_are_listed_with_modal_editing_alone),
    Test::headless_only("modal_editing_can_be_turned_on_and_off_in_review", crate::review_keys::modal_editing_can_be_turned_on_and_off_in_review),
    Test::headless_only("the_next_file_can_be_one_that_a_sparse_checkout_leaves_out", crate::review_keys::the_next_file_can_be_one_that_a_sparse_checkout_leaves_out),
    Test::headless_only("review_ends_the_insert_mode_of_modal_editing", crate::review_keys::review_ends_the_insert_mode_of_modal_editing),
    Test::headless_only("r_goes_through_a_whole_review_side_by_side", crate::review_marks::r_goes_through_a_whole_review_side_by_side),
    Test::headless_only("r_goes_through_a_whole_review_in_one_column", crate::review_marks::r_goes_through_a_whole_review_in_one_column),
    Test::headless_only("r_goes_through_a_whole_review_in_the_full_file", crate::review_marks::r_goes_through_a_whole_review_in_the_full_file),
    Test::headless_only("r_goes_through_a_long_wrapped_line_side_by_side", crate::review_marks::r_goes_through_a_long_wrapped_line_side_by_side),
    Test::headless_only("r_goes_through_a_long_wrapped_line_in_one_column", crate::review_marks::r_goes_through_a_long_wrapped_line_in_one_column),
    Test::headless_only("r_goes_through_a_long_wrapped_line_in_the_full_file", crate::review_marks::r_goes_through_a_long_wrapped_line_in_the_full_file),
    Test::headless_only("what_an_agent_writes_is_open_again", crate::review_marks::what_an_agent_writes_is_open_again),
    Test::headless_only("a_key_marks_what_was_in_sight_and_not_what_came_since", crate::review_marks::a_key_marks_what_was_in_sight_and_not_what_came_since),
    Test::headless_only("r_goes_back_to_a_line_that_is_written_since", crate::review_marks::r_goes_back_to_a_line_that_is_written_since),
    Test::headless_only("r_goes_back_to_lines_that_were_in_sight_and_are_removed_since", crate::review_marks::r_goes_back_to_lines_that_were_in_sight_and_are_removed_since),
    Test::headless_only("u_takes_back_what_was_done_last_through_all_files", crate::review_marks::u_takes_back_what_was_done_last_through_all_files),
    Test::headless_only("the_current_line_is_lit_on_the_side_with_the_keys", crate::review_marks::the_current_line_is_lit_on_the_side_with_the_keys),
    Test::headless_only("u_goes_to_the_change_whose_mark_it_takes_back", crate::review_marks::u_goes_to_the_change_whose_mark_it_takes_back),
    Test::headless_only("a_key_behind_the_file_that_u_opens_leaves_the_caret", crate::review_marks::a_key_behind_the_file_that_u_opens_leaves_the_caret),
    Test::headless_only("u_goes_to_added_lines_that_have_moved", crate::review_marks::u_goes_to_added_lines_that_have_moved),
    Test::headless_only("a_box_marks_its_change_and_that_of_the_file_all", crate::review_marks::a_box_marks_its_change_and_that_of_the_file_all),
    Test::headless_only("u_puts_marks_back_that_a_box_has_taken_off", crate::review_marks::u_puts_marks_back_that_a_box_has_taken_off),
    Test::headless_only("the_box_of_a_change_stays_in_view_with_it", crate::review_marks::the_box_of_a_change_stays_in_view_with_it),
    Test::headless_only("a_tick_stays_with_review_off_and_source_control_has_none", crate::review_marks::a_tick_stays_with_review_off_and_source_control_has_none),
    Test::headless_only("a_difference_of_source_control_has_no_marks_of_the_same_base", crate::review_marks::a_difference_of_source_control_has_no_marks_of_the_same_base),
    Test::headless_only("a_file_opens_at_its_first_open_change", crate::review_marks::a_file_opens_at_its_first_open_change),
    Test::headless_only("a_file_opens_at_its_first_open_change_after_one_without_marks", crate::review_marks::a_file_opens_at_its_first_open_change_after_one_without_marks),
    Test::headless_only("r_marks_a_file_without_text_as_a_whole", crate::review_marks::r_marks_a_file_without_text_as_a_whole),
    Test::headless_only("r_marks_a_file_without_changed_lines_as_a_whole", crate::review_marks::r_marks_a_file_without_changed_lines_as_a_whole),
    Test::headless_only("what_cannot_be_opened_is_named_at_the_end", crate::review_marks::what_cannot_be_opened_is_named_at_the_end),
    Test::headless_only("shift_r_marks_the_changes_of_a_function", crate::review_marks::shift_r_marks_the_changes_of_a_function),
    Test::headless_only("shift_r_stays_in_a_file_until_it_is_done", crate::review_marks::shift_r_stays_in_a_file_until_it_is_done),
    Test::headless_only("shift_r_leaves_what_was_removed_above_the_function", crate::review_marks::shift_r_leaves_what_was_removed_above_the_function),
    Test::headless_only("what_changed_before_it_was_marked_with_others_is_left", crate::review_marks::what_changed_before_it_was_marked_with_others_is_left),
    Test::headless_only("a_file_that_nobody_has_marked_has_no_box_with_review_off", crate::review_marks::a_file_that_nobody_has_marked_has_no_box_with_review_off),
    Test::headless_only("each_line_shows_how_far_its_change_is_reviewed", crate::review_marks::each_line_shows_how_far_its_change_is_reviewed),
    Test::headless_only("u_takes_nothing_back_on_another_branch", crate::review_marks::u_takes_nothing_back_on_another_branch),
    Test::headless_only("the_menu_of_a_line_marks_too", crate::review_marks::the_menu_of_a_line_marks_too),
    Test::headless_only("r_waits_for_the_marks_of_a_file_that_has_just_opened", crate::review_marks::r_waits_for_the_marks_of_a_file_that_has_just_opened),
    Test::headless_only("a_text_with_a_nul_or_with_old_line_ends_is_reviewed_by_its_lines", crate::review_marks::a_text_with_a_nul_or_with_old_line_ends_is_reviewed_by_its_lines),
    Test::headless_only("r_goes_through_each_file_once_and_tells_what_is_left", crate::review_marks::r_goes_through_each_file_once_and_tells_what_is_left),
    Test::headless_only("a_picture_that_is_written_since_is_not_told_as_reviewed", crate::review_marks::a_picture_that_is_written_since_is_not_told_as_reviewed),
    Test::headless_only("u_tells_of_a_mark_in_a_file_that_has_left_the_list", crate::review_marks::u_tells_of_a_mark_in_a_file_that_has_left_the_list),
    Test::headless_only("u_in_the_list_tells_of_a_file_that_has_left_it", crate::review_marks::u_in_the_list_tells_of_a_file_that_has_left_it),
    Test::headless_only("u_goes_on_from_a_mark_that_is_there_no_more", crate::review_marks::u_goes_on_from_a_mark_that_is_there_no_more),
    Test::headless_only("r_from_the_panel_opens_a_file_and_goes_into_it", crate::review_marks::r_from_the_panel_opens_a_file_and_goes_into_it),
    Test::headless_only("r_does_nothing_from_the_panel_with_review_off", crate::review_marks::r_does_nothing_from_the_panel_with_review_off),
    Test::headless_only("r_stays_in_a_file_until_it_is_done", crate::review_marks::r_stays_in_a_file_until_it_is_done),
    Test::headless_only("r_goes_back_to_a_change_before_the_caret", crate::review_marks::r_goes_back_to_a_change_before_the_caret),
    Test::headless_only("the_next_open_change_is_in_another_file_after_the_last_one", crate::review_marks::the_next_open_change_is_in_another_file_after_the_last_one),
    Test::headless_only("two_keys_go_to_the_review_and_to_the_branches", crate::review_keys::two_keys_go_to_the_review_and_to_the_branches),
    Test::headless_only("two_keys_go_to_the_review_and_to_the_branches_from_vims_modes", crate::review_keys::two_keys_go_to_the_review_and_to_the_branches_from_vims_modes),
    Test::headless_only("r_does_not_go_on_from_a_file_that_was_left", crate::review_marks::r_does_not_go_on_from_a_file_that_was_left),
    Test::headless_only("what_a_view_goes_past_was_not_in_sight", crate::review_marks::what_a_view_goes_past_was_not_in_sight),
    Test::headless_only("what_moves_on_the_way_to_the_caret_was_not_in_sight", crate::review_marks::what_moves_on_the_way_to_the_caret_was_not_in_sight),
    Test::headless_only("what_the_caret_goes_through_with_a_key_held_was_in_sight", crate::review_marks::what_the_caret_goes_through_with_a_key_held_was_in_sight),
    Test::headless_only("what_is_above_the_last_change_was_not_in_sight", crate::review_marks::what_is_above_the_last_change_was_not_in_sight),
    Test::headless_only("what_is_read_with_review_off_was_not_in_sight", crate::review_marks::what_is_read_with_review_off_was_not_in_sight),
    Test::headless_only("what_a_tab_shows_behind_another_was_not_in_sight", crate::review_marks::what_a_tab_shows_behind_another_was_not_in_sight),
    Test::headless_only("nothing_is_marked_by_a_key_with_review_off", crate::review_marks::nothing_is_marked_by_a_key_with_review_off),
    Test::headless_only("undo_in_a_box_takes_back_no_mark", crate::review_marks::undo_in_a_box_takes_back_no_mark),
    Test::headless_only("a_line_is_seen_once_all_of_its_row_is_in_view", crate::review_marks::a_line_is_seen_once_all_of_its_row_is_in_view),
    Test::headless_only("a_box_is_of_the_file_that_its_tab_shows_now", crate::review_marks::a_box_is_of_the_file_that_its_tab_shows_now),
    Test::headless_only("a_comment_within_a_change_leaves_its_lines_to_be_seen", crate::review_marks::a_comment_within_a_change_leaves_its_lines_to_be_seen),
    Test::headless_only("the_list_of_files_has_its_keys_until_one_goes_into_the_text", crate::review_keys::the_list_of_files_has_its_keys_until_one_goes_into_the_text),
    Test::headless_only("the_keys_of_changes_work_from_the_panel", crate::review_keys::the_keys_of_changes_work_from_the_panel),
    Test::headless_only("keys_of_the_panel_type_nothing_with_review_off", crate::review_keys::keys_of_the_panel_type_nothing_with_review_off),
    Test::headless_only("a_key_of_changes_opens_a_file_of_the_list_while_none_is_in_front", crate::review_keys::a_key_of_changes_opens_a_file_of_the_list_while_none_is_in_front),
    Test::headless_only("the_command_of_the_panel_gives_the_keys_to_the_list", crate::review_keys::the_command_of_the_panel_gives_the_keys_to_the_list),
    Test::headless_only("a_double_click_on_a_row_that_opens_nothing_leaves_the_keys_in_the_list", crate::review_keys::a_double_click_on_a_row_that_opens_nothing_leaves_the_keys_in_the_list),
    Test::headless_only("a_press_on_a_name_gives_the_keys_to_the_list", crate::review_keys::a_press_on_a_name_gives_the_keys_to_the_list),
    Test::headless_only("shift_c_from_the_panel_stays_there_with_review_off", crate::review_keys::shift_c_from_the_panel_stays_there_with_review_off),
    Test::headless_only("the_keys_of_the_list_begin_at_its_first_file", crate::review_keys::the_keys_of_the_list_begin_at_its_first_file),
    Test::headless_only("files_turn_in_their_tabs_and_back_on_their_lines", crate::review_files::files_turn_in_their_tabs_and_back_on_their_lines),
    Test::headless_only("a_file_opens_in_its_difference_at_the_line_asked_for", crate::review_files::a_file_opens_in_its_difference_at_the_line_asked_for),
    Test::headless_only("a_text_and_its_marks_stay_while_the_branch_below_changes", crate::review_files::a_text_and_its_marks_stay_while_the_branch_below_changes),
    Test::headless_only("a_line_asked_for_is_in_view_once_the_old_text_is_there", crate::review_files::a_line_asked_for_is_in_view_once_the_old_text_is_there),
    Test::headless_only("a_file_does_not_turn_by_an_answer_of_the_review_before", crate::review_files::a_file_does_not_turn_by_an_answer_of_the_review_before),
    Test::headless_only("a_file_turns_once_it_differs_and_stays_a_difference", crate::review_files::a_file_turns_once_it_differs_and_stays_a_difference),
    Test::headless_only("a_file_is_shown_as_itself_until_there_is_a_base", crate::review_files::a_file_is_shown_as_itself_until_there_is_a_base),
    Test::headless_only("a_difference_goes_along_to_another_base", crate::review_files::a_difference_goes_along_to_another_base),
    Test::headless_only("a_file_closed_as_its_difference_opens_where_it_was", crate::review_files::a_file_closed_as_its_difference_opens_where_it_was),
    Test::headless_only("a_click_in_source_control_opens_the_difference_with_the_base", crate::review_files::a_click_in_source_control_opens_the_difference_with_the_base),
    Test::headless_only("a_difference_from_the_list_stays_while_the_list_is_there", crate::review_files::a_difference_from_the_list_stays_while_the_list_is_there),
    Test::headless_only("a_difference_from_the_list_goes_with_the_list", crate::review_files::a_difference_from_the_list_goes_with_the_list),
    Test::headless_only("a_difference_from_the_list_is_known_after_a_restart", crate::review_files::a_difference_from_the_list_is_known_after_a_restart),
    Test::headless_only("a_wrapped_file_turns_with_the_caret_at_its_height", crate::review_files::a_wrapped_file_turns_with_the_caret_at_its_height),
    Test::headless_only("a_caret_in_the_old_text_goes_to_the_line_beside_it", crate::review_files::a_caret_in_the_old_text_goes_to_the_line_beside_it),
    Test::headless_only("a_jump_back_goes_to_the_line_of_a_file_that_has_turned", crate::review_files::a_jump_back_goes_to_the_line_of_a_file_that_has_turned),
    Test::headless_only("git_is_asked_for_the_files_in_sight_alone", crate::review_files::git_is_asked_for_the_files_in_sight_alone),
    Test::headless_only("s_goes_round_the_views_with_the_caret_on_its_line", crate::unified::s_goes_round_the_views_with_the_caret_on_its_line),
    Test::headless_only("a_press_on_the_path_of_a_side_brings_the_keys_there", crate::unified::a_press_on_the_path_of_a_side_brings_the_keys_there),
    Test::headless_only("a_press_of_the_switch_leaves_the_caret_on_the_old_side", crate::unified::a_press_of_the_switch_leaves_the_caret_on_the_old_side),
    Test::headless_only("s_brings_the_note_where_there_is_no_difference", crate::unified::s_brings_the_note_where_there_is_no_difference),
    Test::headless_only("a_new_and_a_deleted_file_have_one_column_whatever_is_chosen", crate::unified::a_new_and_a_deleted_file_have_one_column_whatever_is_chosen),
    Test::headless_only("a_deleted_file_that_is_back_has_two_sides_again", crate::unified::a_deleted_file_that_is_back_has_two_sides_again),
    Test::headless_only("the_caret_stays_on_its_line_while_a_side_changes", crate::unified::the_caret_stays_on_its_line_while_a_side_changes),
    Test::headless_only("edits_at_random_leave_the_column_of_its_sides", crate::unified::edits_at_random_leave_the_column_of_its_sides),
    Test::headless_only("a_number_of_a_line_is_the_files_and_a_removed_line_says_so", crate::unified::a_number_of_a_line_is_the_files_and_a_removed_line_says_so),
    Test::headless_only("a_server_is_asked_for_the_files_line_and_not_from_a_removed_one", crate::unified::a_server_is_asked_for_the_files_line_and_not_from_a_removed_one),
    Test::headless_only("unsaved_text_stays_with_the_tab_in_every_view", crate::unified::unsaved_text_stays_with_the_tab_in_every_view),
    Test::headless_only("a_key_that_writes_in_one_column_offers_the_file", crate::unified::a_key_that_writes_in_one_column_offers_the_file),
    Test::headless_only("no_command_edits_in_one_column", crate::unified::no_command_edits_in_one_column),
    Test::headless_only("a_copy_over_both_sides_has_their_lines_alone", crate::unified::a_copy_over_both_sides_has_their_lines_alone),
    Test::headless_only("a_word_is_found_in_a_removed_line_too", crate::unified::a_word_is_found_in_a_removed_line_too),
    Test::headless_only("a_search_and_carets_in_one_column_do_not_go_along_to_another_file", crate::unified::a_search_and_carets_in_one_column_do_not_go_along_to_another_file),
    Test::headless_only("each_column_has_the_find_bar_over_it", crate::unified::each_column_has_the_find_bar_over_it),
    Test::headless_only("the_keys_of_a_find_field_go_along_and_leave_the_view_before", crate::unified::the_keys_of_a_find_field_go_along_and_leave_the_view_before),
    Test::headless_only("a_view_that_comes_back_waits_for_nothing", crate::unified::a_view_that_comes_back_waits_for_nothing),
    Test::headless_only("what_the_full_file_shows_is_hidden_again_after_it", crate::unified::what_the_full_file_shows_is_hidden_again_after_it),
    Test::headless_only("a_text_of_any_shape_is_shown_in_one_column", crate::unified::a_text_of_any_shape_is_shown_in_one_column),
    Test::headless_only("the_view_is_the_window_tabs_and_is_there_after_a_restart", crate::unified::the_view_is_the_window_tabs_and_is_there_after_a_restart),
    Test::headless_only("a_file_from_the_list_in_one_column_becomes_the_file_with_review_off", crate::unified::a_file_from_the_list_in_one_column_becomes_the_file_with_review_off),
    Test::headless_only("a_long_file_lays_out_what_is_shown_alone", crate::unified::a_long_file_lays_out_what_is_shown_alone),
    Test::headless_only("the_switch_shows_the_view_that_is_chosen", crate::unified::the_switch_shows_the_view_that_is_chosen),
    Test::headless_only("a_split_goes_on_with_the_same_lines_in_one_column", crate::unified::a_split_goes_on_with_the_same_lines_in_one_column),
    Test::headless_only("a_press_of_the_switch_brings_its_group_in_front", crate::unified::a_press_of_the_switch_brings_its_group_in_front),
    Test::headless_only("a_renamed_file_and_a_problem_in_it_are_in_one_column", crate::unified::a_renamed_file_and_a_problem_in_it_are_in_one_column),
    Test::headless_only("the_path_is_that_of_the_file_that_came_last_to_the_tab", crate::unified::the_path_is_that_of_the_file_that_came_last_to_the_tab),
    Test::headless_only("the_one_column_goes_along_to_another_group_of_tabs", crate::unified::the_one_column_goes_along_to_another_group_of_tabs),
    Test::headless_only("the_full_file_begins_with_the_line_below_hidden_ones", crate::unified::the_full_file_begins_with_the_line_below_hidden_ones),
    Test::headless_only("the_caret_keeps_its_height_far_into_a_wrapped_line", crate::unified::the_caret_keeps_its_height_far_into_a_wrapped_line),
    Test::headless_only("a_change_opens_with_the_caret_on_its_first_row", crate::unified::a_change_opens_with_the_caret_on_its_first_row),
    Test::headless_only("a_tab_behind_another_takes_the_view_once_it_is_in_front", crate::unified::a_tab_behind_another_takes_the_view_once_it_is_in_front),
    Test::headless_only("the_place_in_the_status_bar_is_the_files", crate::unified::the_place_in_the_status_bar_is_the_files),
    Test::headless_only("a_file_without_text_to_compare_keeps_its_view_and_says_why", crate::unified::a_file_without_text_to_compare_keeps_its_view_and_says_why),
    Test::headless_only("the_line_ending_is_not_changed_in_one_column", crate::unified::the_line_ending_is_not_changed_in_one_column),
    Test::headless_only("a_hover_is_told_of_the_files_line", crate::unified::a_hover_is_told_of_the_files_line),
    Test::headless_only("a_box_is_passed_by_the_caret_and_takes_no_click", crate::comment_rows::a_box_is_passed_by_the_caret_and_takes_no_click),
    Test::headless_only("pages_go_past_a_box_that_is_higher_than_the_view", crate::comment_rows::pages_go_past_a_box_that_is_higher_than_the_view),
    Test::headless_only("a_change_with_a_box_in_it_is_one_change", crate::comment_rows::a_change_with_a_box_in_it_is_one_change),
    Test::headless_only("a_line_with_a_comment_is_shown_with_those_around_it", crate::comment_rows::a_line_with_a_comment_is_shown_with_those_around_it),
    Test::headless_only("a_view_that_begins_in_a_box_stays_there", crate::comment_rows::a_view_that_begins_in_a_box_stays_there),
    Test::headless_only("a_file_without_changes_takes_comments_in_review", crate::comment_box::a_file_without_changes_takes_comments_in_review),
    Test::headless_only("a_box_types_each_key", crate::comment_box::a_box_types_each_key),
    Test::headless_only("a_box_types_each_key_in_vims_style", crate::comment_box::a_box_types_each_key_in_vims_style),
    Test::headless_only("the_note_and_the_menu_of_a_line_open_a_box_too", crate::comment_box::the_note_and_the_menu_of_a_line_open_a_box_too),
    Test::headless_only("a_box_out_of_sight_stays_open", crate::comment_box::a_box_out_of_sight_stays_open),
    Test::headless_only("each_line_of_a_deleted_file_takes_a_comment", crate::comment_box::each_line_of_a_deleted_file_takes_a_comment),
    Test::headless_only("a_box_that_is_shown_nowhere_is_closed", crate::comment_box::a_box_that_is_shown_nowhere_is_closed),
    Test::headless_only("a_box_is_as_high_as_its_text", crate::comment_box::a_box_is_as_high_as_its_text),
    Test::headless_only("a_box_goes_under_the_lines_that_stick_at_the_top", crate::comment_box::a_box_goes_under_the_lines_that_stick_at_the_top),
    Test::headless_only("an_emptied_comment_is_gone_after_its_window_ends", crate::comment_box::an_emptied_comment_is_gone_after_its_window_ends),
    Test::headless_only("an_agent_changes_a_file_without_changes_under_an_open_box", crate::comment_box::an_agent_changes_a_file_without_changes_under_an_open_box),
    Test::headless_only("an_emptied_comment_is_gone_with_its_window", crate::comment_box::an_emptied_comment_is_gone_with_its_window),
    Test::headless_only("an_emptied_comment_is_gone_with_its_window_tab", crate::comment_box::an_emptied_comment_is_gone_with_its_window_tab),
    Test::headless_only("an_emptied_comment_is_gone_with_another_folder_in_its_window", crate::comment_box::an_emptied_comment_is_gone_with_another_folder_in_its_window),
    Test::headless_only("the_lines_that_stick_are_those_of_the_line_over_a_box", crate::comment_box::the_lines_that_stick_are_those_of_the_line_over_a_box),
    Test::headless_only("a_box_opens_below_the_lines_that_stick", crate::comment_box::a_box_opens_below_the_lines_that_stick),
    Test::headless_only("a_comment_on_a_file_that_is_deleted_since_is_on_its_old_text", crate::comment_box::a_comment_on_a_file_that_is_deleted_since_is_on_its_old_text),
    Test::headless_only("a_box_keeps_its_selection_as_an_agent_changes_its_file", crate::comment_box::a_box_keeps_its_selection_as_an_agent_changes_its_file),
    Test::headless_only("letters_composed_as_an_agent_changes_the_file_go_with_their_field", crate::comment_box::letters_composed_as_an_agent_changes_the_file_go_with_their_field),
    Test::headless_only("a_box_tells_its_lines_and_what_the_first_one_was", crate::comment_box::a_box_tells_its_lines_and_what_the_first_one_was),
    Test::headless_only("a_box_that_is_written_in_comes_into_view", crate::comment_box::a_box_that_is_written_in_comes_into_view),
    Test::headless_only("u_brings_the_one_back_that_was_deleted_last", crate::comment_box::u_brings_the_one_back_that_was_deleted_last),
    Test::headless_only("a_box_goes_along_with_each_letter_typed_above_it", crate::comment_box::a_box_goes_along_with_each_letter_typed_above_it),
    Test::headless_only("a_file_with_comments_keeps_its_place", crate::comment_box::a_file_with_comments_keeps_its_place),
    Test::headless_only("a_shortcut_of_two_keys_works_in_a_box", crate::comment_box::a_shortcut_of_two_keys_works_in_a_box),
    Test::headless_only("a_press_that_closes_a_box_selects_nothing", crate::comment_box::a_press_that_closes_a_box_selects_nothing),
    Test::headless_only("one_caret_is_drawn_while_a_box_is_open", crate::comment_box::one_caret_is_drawn_while_a_box_is_open),
    Test::headless_only("a_box_closes_what_the_pointer_told", crate::comment_box::a_box_closes_what_the_pointer_told),
    Test::headless_only("a_difference_is_at_its_place_as_its_comments_come_late", crate::comment_box::a_difference_is_at_its_place_as_its_comments_come_late),
    Test::headless_only("a_line_stays_under_the_pointer_after_a_start", crate::comment_box::a_line_stays_under_the_pointer_after_a_start),
    Test::headless_only("a_line_stays_under_the_pointer_before_the_comments_come", crate::comment_box::a_line_stays_under_the_pointer_before_the_comments_come),
    Test::headless_only("a_double_click_below_an_open_box_selects_its_word", crate::comment_box::a_double_click_below_an_open_box_selects_its_word),
    Test::headless_only("a_double_click_above_hidden_lines_selects_its_word_and_shows_none", crate::comment_box::a_double_click_above_hidden_lines_selects_its_word_and_shows_none),
    Test::headless_only("a_double_click_goes_on_in_the_empty_place_beside_a_box", crate::comment_box::a_double_click_goes_on_in_the_empty_place_beside_a_box),
    Test::headless_only("the_row_of_the_caret_stays_as_a_box_opens_beside_hidden_lines", crate::comment_box::the_row_of_the_caret_stays_as_a_box_opens_beside_hidden_lines),
    Test::headless_only("a_box_is_closed_with_what_was_typed_after_a_composition", crate::comment_box::a_box_is_closed_with_what_was_typed_after_a_composition),
    Test::headless_only("what_a_key_took_out_of_a_composition_does_not_come_back", crate::comment_box::what_a_key_took_out_of_a_composition_does_not_come_back),
    Test::headless_only("comments_deleted_before_they_were_written_come_back_in_order", crate::comment_box::comments_deleted_before_they_were_written_come_back_in_order),
    Test::headless_only("a_box_has_room_for_what_is_composed", crate::comment_box::a_box_has_room_for_what_is_composed),
    Test::headless_only("shift_alone_leaves_what_is_composed", crate::comment_box::shift_alone_leaves_what_is_composed),
    Test::headless_only("the_first_line_stays_as_a_comment_comes_after_a_box_was_opened", crate::comment_box::the_first_line_stays_as_a_comment_comes_after_a_box_was_opened),
    Test::headless_only("what_is_composed_in_a_box_is_kept_by_a_quit", crate::comment_box::what_is_composed_in_a_box_is_kept_by_a_quit),
    Test::headless_only("a_double_click_on_a_line_with_a_comment_does_not_open_that", crate::comment_box::a_double_click_on_a_line_with_a_comment_does_not_open_that),
    Test::headless_only("boxes_of_both_sides_are_beside_each_other", crate::comment_box::boxes_of_both_sides_are_beside_each_other),
    Test::headless_only("a_press_on_the_first_row_of_a_difference_stays_there", crate::comment_box::a_press_on_the_first_row_of_a_difference_stays_there),
    Test::headless_only("c_on_the_same_selection_opens_the_same_comment", crate::comment_box::c_on_the_same_selection_opens_the_same_comment),
    Test::headless_only("a_selection_by_shift_ends_with_the_caret_where_it_was", crate::comment_box::a_selection_by_shift_ends_with_the_caret_where_it_was),
    Test::headless_only("a_selection_that_is_made_beside_a_comment_stays", crate::comment_box::a_selection_that_is_made_beside_a_comment_stays),
    Test::headless_only("a_selection_ends_with_no_other_comment_than_its_own", crate::comment_box::a_selection_ends_with_no_other_comment_than_its_own),
    Test::headless_only("a_selection_ends_as_its_comment_is_written_or_left", crate::comment_box::a_selection_ends_as_its_comment_is_written_or_left),
    Test::headless_only("a_selection_ends_as_its_comment_is_written_or_left_in_vims_style", crate::comment_box::a_selection_ends_as_its_comment_is_written_or_left_in_vims_style),
    Test::headless_only("the_difference_of_source_control_shows_the_comments_of_its_file", crate::comment_box::the_difference_of_source_control_shows_the_comments_of_its_file),
    Test::headless_only("comments_go_along_with_a_renamed_file_and_stay_in_a_deleted_one", crate::comment_box::comments_go_along_with_a_renamed_file_and_stay_in_a_deleted_one),
    Test::headless_only("a_box_is_open_in_one_of_two_splits", crate::comment_box::a_box_is_open_in_one_of_two_splits),
    Test::headless_only("a_letter_in_one_of_many_boxes_in_a_long_file_is_quick", crate::comment_box::a_letter_in_one_of_many_boxes_in_a_long_file_is_quick),
    Test::headless_only("a_press_in_a_box_has_the_keys_there", crate::comment_box::a_press_in_a_box_has_the_keys_there),
    Test::headless_only("the_button_at_the_end_of_a_line_opens_its_box", crate::comment_box::the_button_at_the_end_of_a_line_opens_its_box),
    Test::headless_only("the_button_in_a_selection_takes_all_its_lines", crate::comment_box::the_button_in_a_selection_takes_all_its_lines),
    Test::headless_only("a_letter_in_a_box_counts_no_row_anew", crate::comment_box::a_letter_in_a_box_counts_no_row_anew),
    Test::headless_only("each_way_to_close_a_box_keeps_its_text", crate::comment_box::each_way_to_close_a_box_keeps_its_text),
    Test::headless_only("a_box_that_is_open_at_the_end_is_kept", crate::comment_box::a_box_that_is_open_at_the_end_is_kept),
    Test::headless_only("a_deleted_comment_comes_back_after_another_file_too", crate::comment_box::a_deleted_comment_comes_back_after_another_file_too),
    Test::headless_only("what_a_narrow_box_has_is_all_within_it", crate::comment_box::what_a_narrow_box_has_is_all_within_it),
    Test::headless_only("an_agent_writes_the_file_under_an_open_box", crate::comment_box::an_agent_writes_the_file_under_an_open_box),
    Test::headless_only("a_box_shows_what_another_window_makes_of_its_text", crate::comment_box::a_box_shows_what_another_window_makes_of_its_text),
    Test::headless_only("an_input_method_takes_its_keys_in_a_box_first", crate::comment_box::an_input_method_takes_its_keys_in_a_box_first),
    Test::headless_only("c_says_why_there_is_no_box", crate::comment_box::c_says_why_there_is_no_box),
    Test::headless_only("the_line_below_hidden_ones_is_the_first_after_one_column", crate::unified::the_line_below_hidden_ones_is_the_first_after_one_column),
    Test::headless_only("the_mode_goes_along_to_the_other_view", crate::unified::the_mode_goes_along_to_the_other_view),
    Test::headless_only("one_column_opens_where_the_file_and_the_session_were", crate::unified::one_column_opens_where_the_file_and_the_session_were),
    Test::headless_only("a_place_to_the_right_stays_in_every_view", crate::unified::a_place_to_the_right_stays_in_every_view),
    Test::headless_only("a_caret_whose_line_goes_is_on_the_line_above_it", crate::unified::a_caret_whose_line_goes_is_on_the_line_above_it),
    Test::headless_only("the_next_change_of_a_new_file_is_its_next_function", crate::changes::the_next_change_of_a_new_file_is_its_next_function),
    Test::headless_only("a_run_over_three_functions_has_three_changes_in_each_view", crate::changes::a_run_over_three_functions_has_three_changes_in_each_view),
    Test::headless_only("the_caret_stays_as_a_tree_comes_and_the_next_change_goes_by_it", crate::changes::the_caret_stays_as_a_tree_comes_and_the_next_change_goes_by_it),
    Test::headless_only("an_edit_moves_a_change_under_the_caret", crate::changes::an_edit_moves_a_change_under_the_caret),
    Test::headless_only("review_goes_back_into_a_file_at_its_last_function", crate::changes::review_goes_back_into_a_file_at_its_last_function),
    Test::headless_only("a_file_that_ends_with_removed_functions_opens_backwards_at_its_caret", crate::changes::a_file_that_ends_with_removed_functions_opens_backwards_at_its_caret),
    Test::headless_only("each_change_in_view_has_its_colour", crate::unified::each_change_in_view_has_its_colour),
    Test::headless_only("colours_that_come_later_are_in_one_column_too", crate::unified::colours_that_come_later_are_in_one_column_too),
    Test::headless_only("the_note_tells_why_one_column_takes_no_edit", crate::unified::the_note_tells_why_one_column_takes_no_edit),
    Test::headless_only("the_note_says_that_the_file_of_one_column_is_not_on_disk", crate::unified::the_note_says_that_the_file_of_one_column_is_not_on_disk),
    Test::headless_only("a_breakpoint_is_on_the_files_line_in_one_column", crate::breakpoints::a_breakpoint_is_on_the_files_line_in_one_column),
    Test::headless_only("a_caret_keeps_its_height_when_a_file_opens_in_front_of_its_difference", crate::review_files::a_caret_keeps_its_height_when_a_file_opens_in_front_of_its_difference),
    Test::headless_only("a_caret_far_into_a_wrapped_line_keeps_its_height_at_each_turn", crate::review_files::a_caret_far_into_a_wrapped_line_keeps_its_height_at_each_turn),
    Test::headless_only("the_line_below_hidden_ones_is_the_first_of_the_file", crate::review_files::the_line_below_hidden_ones_is_the_first_of_the_file),
    Test::headless_only("a_caret_in_view_keeps_its_height_where_lines_are_hidden", crate::review_files::a_caret_in_view_keeps_its_height_where_lines_are_hidden),
    Test::headless_only("what_is_read_before_the_old_text_is_there_stays", crate::review_files::what_is_read_before_the_old_text_is_there_stays),
    Test::headless_only("the_next_file_in_a_preview_opens_at_its_own_place", crate::review_files::the_next_file_in_a_preview_opens_at_its_own_place),
    Test::headless_only("the_files_open_in_review_are_as_they_were_after_a_restart", crate::review_files::the_files_open_in_review_are_as_they_were_after_a_restart),
    Test::headless_only("a_preview_that_has_turned_opens_where_it_was_left", crate::review_files::a_preview_that_has_turned_opens_where_it_was_left),
    Test::headless_only("a_file_without_its_text_comes_to_the_front_and_turns_later", crate::review_files::a_file_without_its_text_comes_to_the_front_and_turns_later),
    Test::headless_only("the_first_lines_in_view_are_the_same_each_time_review_is_on", crate::review_files::the_first_lines_in_view_are_the_same_each_time_review_is_on),
    Test::headless_only("a_turn_shows_no_more_of_the_hidden_lines", crate::review_files::a_turn_shows_no_more_of_the_hidden_lines),
    Test::headless_only("a_turn_leaves_the_bars_whatever_is_at_the_top", crate::review_files::a_turn_leaves_the_bars_whatever_is_at_the_top),
    Test::headless_only("what_is_expanded_after_a_turn_is_in_view", crate::review_files::what_is_expanded_after_a_turn_is_in_view),
    Test::headless_only("a_file_opens_in_review_in_the_split_it_would_open_in_without", crate::review_files::a_file_opens_in_review_in_the_split_it_would_open_in_without),
    Test::headless_only("a_closed_diff_lets_go_of_the_heads_text", diff::a_closed_diff_lets_go_of_the_heads_text),
    Test::headless_only("a_tab_closed_by_its_button_leaves_the_one_in_front", crate::closing_tabs::a_tab_closed_by_its_button_leaves_the_one_in_front),
    Test::headless_only("a_tab_closed_by_a_middle_click_leaves_the_one_in_front", crate::closing_tabs::a_tab_closed_by_a_middle_click_leaves_the_one_in_front),
    Test::headless_only("a_tab_closed_by_its_menu_leaves_the_one_in_front", crate::closing_tabs::a_tab_closed_by_its_menu_leaves_the_one_in_front),
    Test::headless_only("closing_the_others_leaves_the_tab_in_front", crate::closing_tabs::closing_the_others_leaves_the_tab_in_front),
    Test::headless_only("closing_the_others_brings_the_tab_that_stays_to_the_front", crate::closing_tabs::closing_the_others_brings_the_tab_that_stays_to_the_front),
    Test::headless_only("closing_those_on_one_side_leaves_the_tab_in_front", crate::closing_tabs::closing_those_on_one_side_leaves_the_tab_in_front),
    Test::headless_only("the_tab_in_front_closed_with_those_on_one_side_brings_the_one_beside_them", crate::closing_tabs::the_tab_in_front_closed_with_those_on_one_side_brings_the_one_beside_them),
    Test::headless_only("the_tab_in_front_closed_by_a_key_brings_its_neighbour", crate::closing_tabs::the_tab_in_front_closed_by_a_key_brings_its_neighbour),
    Test::headless_only("a_tab_closed_after_the_question_leaves_the_one_in_front", crate::closing_tabs::a_tab_closed_after_the_question_leaves_the_one_in_front),
    Test::headless_only("tabs_that_are_kept_leave_the_one_in_front", crate::closing_tabs::tabs_that_are_kept_leave_the_one_in_front),
    Test::headless_only("a_tab_closed_in_a_split_leaves_the_focus_in_the_other", crate::closing_tabs::a_tab_closed_in_a_split_leaves_the_focus_in_the_other),
    Test::headless_only("closing_a_diff_with_unsaved_text_can_save_it", unsaved_diff::closing_a_diff_with_unsaved_text_can_save_it),
    Test::headless_only("closing_a_diff_with_unsaved_text_can_give_it_up", unsaved_diff::closing_a_diff_with_unsaved_text_can_give_it_up),
    Test::headless_only("closing_a_diff_with_unsaved_text_can_be_cancelled", unsaved_diff::closing_a_diff_with_unsaved_text_can_be_cancelled),
    Test::headless_only("a_diff_with_no_unsaved_text_closes_unasked", unsaved_diff::a_diff_with_no_unsaved_text_closes_unasked),
    Test::headless_only("both_files_of_a_diff_can_be_saved_at_its_close", unsaved_diff::both_files_of_a_diff_can_be_saved_at_its_close),
    Test::headless_only("the_first_file_of_a_diff_alone_can_be_saved_at_its_close", unsaved_diff::the_first_file_of_a_diff_alone_can_be_saved_at_its_close),
    Test::headless_only("the_second_file_of_a_diff_alone_can_be_saved_at_its_close", unsaved_diff::the_second_file_of_a_diff_alone_can_be_saved_at_its_close),
    Test::headless_only("neither_file_of_a_diff_has_to_be_saved_at_its_close", unsaved_diff::neither_file_of_a_diff_has_to_be_saved_at_its_close),
    Test::headless_only("a_diffs_close_cancelled_at_the_second_file_loses_nothing", unsaved_diff::a_diffs_close_cancelled_at_the_second_file_loses_nothing),
    Test::headless_only("a_file_compared_with_itself_is_asked_about_once", unsaved_diff::a_file_compared_with_itself_is_asked_about_once),
    Test::headless_only("a_diff_closed_after_its_files_tab_asks", unsaved_diff::a_diff_closed_after_its_files_tab_asks),
    Test::headless_only("a_files_tab_closed_after_its_diff_asks", unsaved_diff::a_files_tab_closed_after_its_diff_asks),
    Test::headless_only("closing_the_other_tabs_asks_about_a_diff", unsaved_diff::closing_the_other_tabs_asks_about_a_diff),
    Test::headless_only("a_tab_in_italics_with_unsaved_text_does_not_give_way", unsaved_diff::a_tab_in_italics_with_unsaved_text_does_not_give_way),
    Test::headless_only("a_window_without_a_folder_has_its_unsaved_text_after_a_restart", crate::no_folder::a_window_without_a_folder_has_its_unsaved_text_after_a_restart),
    Test::headless_only("the_explorer_of_a_window_without_a_folder_has_no_row", crate::no_folder::the_explorer_of_a_window_without_a_folder_has_no_row),
    Test::headless_only("a_window_without_a_folder_has_nothing_but_unsaved_text_after_a_restart", crate::no_folder::a_window_without_a_folder_has_nothing_but_unsaved_text_after_a_restart),
    Test::headless_only("unsaved_text_of_a_diff_in_a_nested_split_is_there_after_a_restart", crate::no_folder::unsaved_text_of_a_diff_in_a_nested_split_is_there_after_a_restart),
    Test::headless_only("a_window_tab_closed_leaves_its_unsaved_text_to_the_next_window", crate::no_folder::a_window_tab_closed_leaves_its_unsaved_text_to_the_next_window),
    Test::headless_only("unsaved_text_waits_for_a_window_without_a_folder", crate::no_folder::unsaved_text_waits_for_a_window_without_a_folder),
    Test::headless_only("a_crash_after_the_unsaved_text_is_taken_does_not_lose_it", crate::no_folder::a_crash_after_the_unsaved_text_is_taken_does_not_lose_it),
    Test::headless_only("untitled_files_of_two_windows_come_back_in_one", crate::no_folder::untitled_files_of_two_windows_come_back_in_one),
    Test::headless_only("quit_keeps_both_of_two_texts_of_a_file", crate::no_folder::quit_keeps_both_of_two_texts_of_a_file),
    Test::headless_only("a_folder_opened_in_the_window_leaves_its_unsaved_text_to_the_next", crate::no_folder::a_folder_opened_in_the_window_leaves_its_unsaved_text_to_the_next),
    Test::headless_only("quit_keeps_the_text_that_waits_too", crate::no_folder::quit_keeps_the_text_that_waits_too),
    Test::headless_only("a_folders_window_closed_beside_another_keeps_its_unsaved_text", crate::no_folder::a_folders_window_closed_beside_another_keeps_its_unsaved_text),
    Test::headless_only("a_window_without_a_folder_closed_beside_another_leaves_its_unsaved_text", crate::no_folder::a_window_without_a_folder_closed_beside_another_leaves_its_unsaved_text),
    Test::headless_only("files_from_the_system_open_in_the_window_in_front", crate::given::files_from_the_system_open_in_the_window_in_front),
    #[cfg(target_os = "macos")]
    Test::headless_only("a_file_from_the_system_is_the_one_that_is_open_already", crate::given::a_file_from_the_system_is_the_one_that_is_open_already),
    Test::headless_only("a_folder_from_the_system_opens_as_a_tab", crate::given::a_folder_from_the_system_opens_as_a_tab),
    Test::headless_only("a_file_that_is_given_with_its_folder_opens_in_the_tab_of_that", crate::given::a_file_that_is_given_with_its_folder_opens_in_the_tab_of_that),
    #[cfg(target_os = "macos")]
    Test::headless_only("a_new_window_has_the_folder_of_the_given_file_in_front", crate::given::a_new_window_has_the_folder_of_the_given_file_in_front),
    #[cfg(target_os = "macos")]
    Test::headless_only("files_from_the_system_open_a_window_when_there_is_none", crate::given::files_from_the_system_open_a_window_when_there_is_none),
    Test::headless_only("a_file_of_this_machine_opens_beside_a_window_of_another", crate::given::a_file_of_this_machine_opens_beside_a_window_of_another),
    Test::headless_only("a_file_of_this_machine_opens_in_a_window_of_it_behind_one_of_another", crate::given::a_file_of_this_machine_opens_in_a_window_of_it_behind_one_of_another),
    Test::headless_only("a_second_start_with_no_path_leaves_the_window_in_front", crate::given::a_second_start_with_no_path_leaves_the_window_in_front),
    Test::headless_only("a_second_start_with_no_path_leaves_a_window_behind_where_it_is", crate::given::a_second_start_with_no_path_leaves_a_window_behind_where_it_is),
    #[cfg(target_os = "macos")]
    Test::headless_only("the_menu_bar_opens_a_window_when_there_is_none", crate::no_folder::the_menu_bar_opens_a_window_when_there_is_none),
    #[cfg(target_os = "macos")]
    Test::headless_only("the_menu_bar_quits_when_there_is_no_window", crate::no_folder::the_menu_bar_quits_when_there_is_no_window),
    #[cfg(target_os = "macos")]
    Test::headless_only("the_menu_bar_without_a_window_has_the_keys_of_the_keymap", crate::no_folder::the_menu_bar_without_a_window_has_the_keys_of_the_keymap),
    #[cfg(target_os = "macos")]
    Test::headless_only("the_last_window_closed_leaves_its_unsaved_text_to_the_next", crate::no_folder::the_last_window_closed_leaves_its_unsaved_text_to_the_next),
    Test::headless_only("an_update_with_nothing_unsaved_asks_nothing", crate::restarting::an_update_with_nothing_unsaved_asks_nothing),
    Test::headless_only("an_update_that_is_cancelled_changes_nothing_and_can_be_asked_for_again", crate::restarting::an_update_that_is_cancelled_changes_nothing_and_can_be_asked_for_again),
    Test::headless_only("an_update_can_save_the_file", crate::restarting::an_update_can_save_the_file),
    Test::headless_only("an_update_without_saving_keeps_the_text_for_the_new_version", crate::restarting::an_update_without_saving_keeps_the_text_for_the_new_version),
    Test::headless_only("an_update_ends_when_a_save_fails", crate::restarting::an_update_ends_when_a_save_fails),
    Test::headless_only("an_update_ends_when_an_untitled_file_gets_no_name", crate::restarting::an_update_ends_when_an_untitled_file_gets_no_name),
    Test::headless_only("an_update_asks_about_the_files_of_two_windows", crate::restarting::an_update_asks_about_the_files_of_two_windows),
    Test::headless_only("enter_gives_no_answer_to_the_updates_question", crate::restarting::enter_gives_no_answer_to_the_updates_question),
    Test::headless_only("the_updates_question_waits_for_a_pause_in_the_typing", crate::restarting::the_updates_question_waits_for_a_pause_in_the_typing),
    Test::headless_only("a_restart_that_asks_nothing_waits_for_a_pause_in_the_typing", crate::restarting::a_restart_that_asks_nothing_waits_for_a_pause_in_the_typing),
    Test::headless_only("an_update_waits_for_the_end_of_a_composition", crate::restarting::an_update_waits_for_the_end_of_a_composition),
    Test::headless_only("a_composition_ends_as_its_window_loses_the_focus", crate::restarting::a_composition_ends_as_its_window_loses_the_focus),
    Test::headless_only("a_composition_ends_as_its_window_closes", crate::restarting::a_composition_ends_as_its_window_closes),
    Test::headless_only("a_composition_ends_as_input_methods_are_turned_off", crate::restarting::a_composition_ends_as_input_methods_are_turned_off),
    Test::headless_only("an_update_waits_for_the_answer_about_a_tab_that_closes", crate::restarting::an_update_waits_for_the_answer_about_a_tab_that_closes),
    Test::headless_only("an_update_waits_for_the_answer_about_quitting", crate::restarting::an_update_waits_for_the_answer_about_quitting),
    Test::headless_only("an_update_does_not_wait_for_a_question_that_closed_with_its_window", crate::restarting::an_update_does_not_wait_for_a_question_that_closed_with_its_window),
    Test::headless_only("an_update_goes_on_with_what_is_known_if_github_takes_no_question", crate::restarting::an_update_goes_on_with_what_is_known_if_github_takes_no_question),
    Test::headless_only("a_refusal_is_not_taken_for_the_latest_version", crate::restarting::a_refusal_is_not_taken_for_the_latest_version),
    Test::headless_only("an_update_to_a_replaced_file_waits_until_github_takes_questions", crate::restarting::an_update_to_a_replaced_file_waits_until_github_takes_questions),
    Test::headless_only("an_update_that_nothing_is_known_of_says_that_github_takes_no_question", crate::restarting::an_update_that_nothing_is_known_of_says_that_github_takes_no_question),
    Test::headless_only("an_update_that_is_refused_for_something_else_says_so", crate::restarting::an_update_that_is_refused_for_something_else_says_so),
    Test::headless_only("an_update_goes_on_with_what_is_known_if_github_is_refused", crate::restarting::an_update_goes_on_with_what_is_known_if_github_is_refused),
    Test::headless_only("an_update_waits_as_long_as_github_says", crate::restarting::an_update_waits_as_long_as_github_says),
    Test::headless_only("a_text_that_comes_by_itself_is_typing", crate::restarting::a_text_that_comes_by_itself_is_typing),
    Test::headless_only("an_update_keeps_the_texts_of_a_folder_open_in_two_windows", crate::restarting::an_update_keeps_the_texts_of_a_folder_open_in_two_windows),
    Test::headless_only("two_windows_that_ask_for_the_update_get_one", crate::restarting::two_windows_that_ask_for_the_update_get_one),
    Test::headless_only("quitting_takes_the_place_of_the_updates_question", crate::restarting::quitting_takes_the_place_of_the_updates_question),
    Test::headless_only("a_failed_update_says_why_and_lapce_goes_on", crate::restarting::a_failed_update_says_why_and_lapce_goes_on),
    Test::headless_only("an_update_shows_and_takes_the_release_that_is_there_now", crate::restarting::an_update_shows_and_takes_the_release_that_is_there_now),
    Test::headless_only("an_update_to_the_version_that_runs_says_so", crate::restarting::an_update_to_the_version_that_runs_says_so),
    Test::headless_only("an_update_that_fails_after_the_question_says_why", crate::restarting::an_update_that_fails_after_the_question_says_why),
    Test::inner("an_update_in_a_process_of_its_own", crate::updating::an_update_in_a_process_of_its_own),
    Test::inner("a_clean_up_in_a_process_of_its_own", crate::updating::a_clean_up_in_a_process_of_its_own),
    Test::inner("a_lapce_that_notes_what_it_is_in_a_process_of_its_own", crate::updating::a_lapce_that_notes_what_it_is_in_a_process_of_its_own),
    Test::headless_only("a_restart_has_the_arguments_that_say_which_lapce_it_is", crate::updating::a_restart_has_the_arguments_that_say_which_lapce_it_is),
    Test::headless_only("an_update_starts_the_new_one_in_place_of_the_old", crate::updating::an_update_starts_the_new_one_in_place_of_the_old),
    Test::headless_only("an_update_that_fails_at_any_step_changes_nothing", crate::updating::an_update_that_fails_at_any_step_changes_nothing),
    Test::headless_only("an_update_cut_off_at_any_step_leaves_a_lapce_that_starts", crate::updating::an_update_cut_off_at_any_step_leaves_a_lapce_that_starts),
    Test::headless_only("a_download_that_is_not_the_released_file_is_refused", crate::updating::a_download_that_is_not_the_released_file_is_refused),
    Test::headless_only("a_release_without_a_checksum_is_not_downloaded", crate::updating::a_release_without_a_checksum_is_not_downloaded),
    Test::headless_only("the_version_that_runs_is_not_downloaded_again", crate::updating::the_version_that_runs_is_not_downloaded_again),
    Test::headless_only("a_release_that_was_taken_back_is_said", crate::updating::a_release_that_was_taken_back_is_said),
    #[cfg(target_os = "macos")]
    Test::headless_only("a_signed_app_is_replaced_by_one_of_its_own_alone", crate::updating::a_signed_app_is_replaced_by_one_of_its_own_alone),
    #[cfg(target_os = "macos")]
    Test::headless_only("an_app_that_was_changed_after_it_was_signed_is_refused", crate::updating::an_app_that_was_changed_after_it_was_signed_is_refused),
    #[cfg(target_os = "macos")]
    Test::headless_only("an_update_that_somebody_else_has_signed_is_not_taken", crate::updating::an_update_that_somebody_else_has_signed_is_not_taken),
    Test::headless_only("a_lapce_that_the_installer_put_there_leaves_a_young_installer", crate::updating::a_lapce_that_the_installer_put_there_leaves_a_young_installer),
    #[cfg(unix)]
    Test::headless_only("a_clean_up_follows_no_link", crate::updating::a_clean_up_follows_no_link),
    Test::headless_only("an_update_says_why_there_is_no_download", crate::updating::an_update_says_why_there_is_no_download),
    #[cfg(unix)]
    Test::headless_only("a_new_version_that_does_not_start_is_not_taken", crate::updating::a_new_version_that_does_not_start_is_not_taken),
    #[cfg(unix)]
    Test::headless_only("a_new_version_that_hangs_is_not_waited_for", crate::updating::a_new_version_that_hangs_is_not_waited_for),
    #[cfg(unix)]
    Test::headless_only("an_update_of_a_place_that_cannot_be_written_downloads_nothing", crate::updating::an_update_of_a_place_that_cannot_be_written_downloads_nothing),
    #[cfg(target_os = "macos")]
    Test::headless_only("a_program_in_no_app_is_not_replaced", crate::updating::a_program_in_no_app_is_not_replaced),
    #[cfg(target_os = "macos")]
    Test::headless_only("an_app_opened_in_its_disk_image_is_to_be_moved_first", crate::updating::an_app_opened_in_its_disk_image_is_to_be_moved_first),
    #[cfg(target_os = "macos")]
    Test::headless_only("an_update_on_a_full_disk_changes_nothing", crate::updating::an_update_on_a_full_disk_changes_nothing),
    #[cfg(target_os = "macos")]
    Test::headless_only("an_updated_app_is_the_same_folder_with_a_whole_signature", crate::updating::an_updated_app_is_the_same_folder_with_a_whole_signature),
    #[cfg(target_os = "macos")]
    Test::headless_only("an_app_on_a_volume_that_cannot_swap_is_renamed", crate::updating::an_app_on_a_volume_that_cannot_swap_is_renamed),
    Test::headless_only("a_lapce_that_starts_leaves_the_update_of_another_alone", crate::updating::a_lapce_that_starts_leaves_the_update_of_another_alone),
    Test::headless_only("an_old_one_that_is_away_for_a_moment_is_waited_for", crate::updating::an_old_one_that_is_away_for_a_moment_is_waited_for),
    Test::headless_only("two_that_update_at_once_leave_the_new_version", crate::updating::two_that_update_at_once_leave_the_new_version),
    Test::headless_only("nothing_is_started_beside_an_old_one_that_does_not_end", crate::updating::nothing_is_started_beside_an_old_one_that_does_not_end),
    #[cfg(windows)]
    Test::headless_only("the_installer_runs_after_the_old_one_and_before_the_new", crate::updating::the_installer_runs_after_the_old_one_and_before_the_new),
    #[cfg(windows)]
    Test::headless_only("the_installer_waits_for_the_other_lapce_to_be_closed", crate::updating::the_installer_waits_for_the_other_lapce_to_be_closed),
    Test::headless_only("quit_with_nothing_unsaved_ends_at_once", crate::quit::quit_with_nothing_unsaved_ends_at_once),
    Test::headless_only("quit_asks_about_an_unsaved_file_and_can_be_cancelled", crate::quit::quit_asks_about_an_unsaved_file_and_can_be_cancelled),
    Test::headless_only("quit_can_save_the_file", crate::quit::quit_can_save_the_file),
    Test::headless_only("quit_without_saving_keeps_the_text_for_the_next_start", crate::quit::quit_without_saving_keeps_the_text_for_the_next_start),
    Test::headless_only("quit_asks_once_about_a_file_a_diff_and_a_second_window", crate::quit::quit_asks_once_about_a_file_a_diff_and_a_second_window),
    Test::headless_only("quit_tells_two_files_of_one_name_apart", crate::quit::quit_tells_two_files_of_one_name_apart),
    Test::headless_only("quit_tells_files_of_one_name_in_two_folders_apart", crate::quit::quit_tells_files_of_one_name_in_two_folders_apart),
    Test::headless_only("quit_keeps_the_texts_of_a_folder_open_in_two_windows", crate::quit::quit_keeps_the_texts_of_a_folder_open_in_two_windows),
    Test::headless_only("texts_of_two_tabs_on_a_folder_are_there_after_each_restart", crate::kept_texts::texts_of_two_tabs_on_a_folder_are_there_after_each_restart),
    Test::headless_only("a_tab_that_is_closed_leaves_its_texts_to_the_next_on_its_folder", crate::kept_texts::a_tab_that_is_closed_leaves_its_texts_to_the_next_on_its_folder),
    Test::headless_only("a_window_that_is_reloaded_has_its_texts", crate::kept_texts::a_window_that_is_reloaded_has_its_texts),
    Test::headless_only("a_file_that_is_opened_again_at_once_has_its_last_place", crate::kept_texts::a_file_that_is_opened_again_at_once_has_its_last_place),
    Test::headless_only("a_session_that_was_cut_costs_no_text", crate::kept_texts::a_session_that_was_cut_costs_no_text),
    Test::headless_only("the_texts_of_an_older_lapce_are_there", crate::kept_texts::the_texts_of_an_older_lapce_are_there),
    #[cfg(unix)]
    Test::headless_only("a_text_that_waits_for_its_file_is_asked_about", crate::kept_texts::a_text_that_waits_for_its_file_is_asked_about),
    #[cfg(unix)]
    Test::headless_only("a_text_that_waits_for_its_file_stays_as_its_folder_is_deleted", crate::kept_texts::a_text_that_waits_for_its_file_stays_as_its_folder_is_deleted),
    #[cfg(unix)]
    Test::headless_only("a_text_that_is_given_up_while_it_waits_does_not_come", crate::kept_texts::a_text_that_is_given_up_while_it_waits_does_not_come),
    #[cfg(unix)]
    Test::headless_only("a_text_that_waits_for_its_file_is_saved_once_that_is_read", crate::kept_texts::a_text_that_waits_for_its_file_is_saved_once_that_is_read),
    #[cfg(unix)]
    Test::headless_only("a_text_that_waits_for_its_file_is_kept_by_a_quit", crate::kept_texts::a_text_that_waits_for_its_file_is_kept_by_a_quit),
    Test::headless_only("a_text_whose_file_cannot_be_read_is_shown_and_saved_elsewhere", crate::kept_texts::a_text_whose_file_cannot_be_read_is_shown_and_saved_elsewhere),
    Test::headless_only("letters_that_are_composed_are_text_at_a_quit", crate::kept_texts::letters_that_are_composed_are_text_at_a_quit),
    Test::headless_only("letters_that_are_composed_are_stored_as_the_system_ends_lapce", crate::kept_texts::letters_that_are_composed_are_stored_as_the_system_ends_lapce),
    Test::headless_only("letters_that_are_composed_are_text_at_a_save_and_a_close", crate::kept_texts::letters_that_are_composed_are_text_at_a_save_and_a_close),
    Test::headless_only("letters_that_are_composed_are_text_as_their_window_tab_closes", crate::kept_texts::letters_that_are_composed_are_text_as_their_window_tab_closes),
    Test::headless_only("an_autosave_leaves_what_is_composed_alone", crate::kept_texts::an_autosave_leaves_what_is_composed_alone),
    Test::headless_only("a_full_disk_keeps_lapce_open_at_a_quit", crate::kept_texts::a_full_disk_keeps_lapce_open_at_a_quit),
    Test::headless_only("a_full_disk_does_not_hold_a_quit_with_nothing_unsaved", crate::kept_texts::a_full_disk_does_not_hold_a_quit_with_nothing_unsaved),
    Test::headless_only("no_text_is_lost_over_many_steps", crate::kept_texts::no_text_is_lost_over_many_steps),
    Test::headless_only("what_is_typed_is_there_after_a_kill", crate::kept_texts::what_is_typed_is_there_after_a_kill),
    Test::headless_only("a_tab_whose_text_is_kept_is_no_preview_after_a_restart", crate::kept_texts::a_tab_whose_text_is_kept_is_no_preview_after_a_restart),
    Test::headless_only("a_preview_that_was_typed_in_is_none_after_a_kill", crate::kept_texts::a_preview_that_was_typed_in_is_none_after_a_kill),
    Test::headless_only("an_untitled_file_without_text_is_the_preview_it_was_after_a_restart", crate::kept_texts::an_untitled_file_without_text_is_the_preview_it_was_after_a_restart),
    Test::headless_only("typing_on_is_kept_every_ten_seconds", crate::kept_texts::typing_on_is_kept_every_ten_seconds),
    Test::headless_only("a_text_that_is_the_disks_is_given_up", crate::kept_texts::a_text_that_is_the_disks_is_given_up),
    Test::headless_only("a_text_of_a_closed_difference_is_given_up", crate::kept_texts::a_text_of_a_closed_difference_is_given_up),
    Test::headless_only("letters_composed_in_the_commit_message_are_kept", crate::kept_texts::letters_composed_in_the_commit_message_are_kept),
    Test::headless_only("a_text_is_given_up_as_soon_as_it_is_saved", crate::kept_texts::a_text_is_given_up_as_soon_as_it_is_saved),
    Test::headless_only("a_text_that_was_saved_just_before_a_kill_is_saved", crate::kept_texts::a_text_that_was_saved_just_before_a_kill_is_saved),
    Test::headless_only("a_text_has_the_new_name_of_its_file_after_a_kill", crate::kept_texts::a_text_has_the_new_name_of_its_file_after_a_kill),
    Test::headless_only("a_text_that_was_saved_or_given_up_does_not_come_after_a_kill", crate::kept_texts::a_text_that_was_saved_or_given_up_does_not_come_after_a_kill),
    Test::headless_only("what_is_typed_on_a_full_disk_is_kept_once_there_is_room", crate::kept_texts::what_is_typed_on_a_full_disk_is_kept_once_there_is_room),
    Test::headless_only("a_long_text_is_written_less_often", crate::kept_texts::a_long_text_is_written_less_often),
    Test::headless_only("each_of_three_commit_messages_is_there", crate::kept_texts::each_of_three_commit_messages_is_there),
    Test::headless_only("a_text_that_waits_for_its_file_keeps_a_diff_without_tabs", crate::unsaved_diff::a_text_that_waits_for_its_file_keeps_a_diff_without_tabs),
    Test::headless_only("each_window_tab_has_its_own_texts_after_a_restart", crate::kept_texts::each_window_tab_has_its_own_texts_after_a_restart),
    Test::headless_only("a_text_whose_file_has_gone_is_saved_there", crate::kept_texts::a_text_whose_file_has_gone_is_saved_there),
    Test::headless_only("quit_stays_open_when_a_save_fails", crate::quit::quit_stays_open_when_a_save_fails),
    Test::headless_only("quit_asks_about_a_file_that_changed_on_disk_and_goes_on", crate::quit::quit_asks_about_a_file_that_changed_on_disk_and_goes_on),
    Test::headless_only("quit_shows_the_window_tab_whose_save_asks", crate::quit::quit_shows_the_window_tab_whose_save_asks),
    Test::headless_only("quit_saves_an_untitled_file_by_its_new_name", crate::quit::quit_saves_an_untitled_file_by_its_new_name),
    Test::headless_only("quit_names_an_untitled_file_in_two_groups_once", crate::quit::quit_names_an_untitled_file_in_two_groups_once),
    Test::headless_only("quit_stays_open_when_an_untitled_file_gets_no_name", crate::quit::quit_stays_open_when_an_untitled_file_gets_no_name),
    Test::headless_only("a_second_quit_asks_no_second_time", crate::quit::a_second_quit_asks_no_second_time),
    Test::headless_only("the_question_goes_to_the_window_that_quits", crate::quit::the_question_goes_to_the_window_that_quits),
    Test::headless_only("a_quit_cancelled_while_it_saves_does_not_end_lapce", crate::quit::a_quit_cancelled_while_it_saves_does_not_end_lapce),
    Test::headless_only("escape_cancels_a_question", crate::quit::escape_cancels_a_question),
    Test::headless_only("enter_saves_and_quits", crate::quit::enter_saves_and_quits),
    Test::headless_only("enter_on_another_answer_gives_that_one", crate::quit::enter_on_another_answer_gives_that_one),
    Test::headless_only("a_question_about_many_files_names_as_many_as_fit", crate::quit::a_question_about_many_files_names_as_many_as_fit),
    #[cfg(target_os = "macos")]
    Test::headless_only("the_menu_bar_leaves_the_key_to_the_command_it_was_given_to", crate::quit::the_menu_bar_leaves_the_key_to_the_command_it_was_given_to),
    #[cfg(target_os = "macos")]
    Test::headless_only("the_menu_bar_leaves_the_key_to_a_command_under_a_condition", crate::quit::the_menu_bar_leaves_the_key_to_a_command_under_a_condition),
    #[cfg(target_os = "macos")]
    Test::headless_only("the_menu_bar_leaves_the_key_to_a_command_of_two_presses", crate::quit::the_menu_bar_leaves_the_key_to_a_command_of_two_presses),
    #[cfg(target_os = "macos")]
    Test::headless_only("the_menu_bar_has_no_key_that_quit_has_under_a_condition", crate::quit::the_menu_bar_has_no_key_that_quit_has_under_a_condition),
    #[cfg(target_os = "macos")]
    Test::headless_only("the_menu_bar_has_no_key_that_quit_has_in_one_mode", crate::quit::the_menu_bar_has_no_key_that_quit_has_in_one_mode),
    #[cfg(target_os = "macos")]
    Test::headless_only("the_menu_bar_has_the_systems_entries_that_hide_apps", crate::quit::the_menu_bar_has_the_systems_entries_that_hide_apps),
    #[cfg(target_os = "macos")]
    Test::headless_only("the_menu_bar_leaves_the_keys_of_hiding_to_the_commands_that_have_them", crate::quit::the_menu_bar_leaves_the_keys_of_hiding_to_the_commands_that_have_them),
    #[cfg(target_os = "macos")]
    Test::headless_only("the_menu_bar_without_a_window_leaves_the_key_of_hiding_too", crate::quit::the_menu_bar_without_a_window_leaves_the_key_of_hiding_too),
    #[cfg(target_os = "macos")]
    Test::headless_only("the_menu_bar_has_the_key_of_quit", crate::quit::the_menu_bar_has_the_key_of_quit),
    #[cfg(target_os = "macos")]
    Test::headless_only("the_menu_bar_has_the_key_that_quit_was_given", crate::quit::the_menu_bar_has_the_key_that_quit_was_given),
    Test::headless_only("a_diff_in_italics_whose_text_is_kept_is_no_preview_after_a_restart", unsaved_diff::a_diff_in_italics_whose_text_is_kept_is_no_preview_after_a_restart),
    Test::headless_only("a_diffs_unsaved_text_is_there_after_a_restart", unsaved_diff::a_diffs_unsaved_text_is_there_after_a_restart),
    Test::headless_only("what_is_typed_after_a_restart_is_there_after_the_next", unsaved_diff::what_is_typed_after_a_restart_is_there_after_the_next),
    Test::headless_only("a_text_saved_after_a_restart_is_not_unsaved_after_the_next", unsaved_diff::a_text_saved_after_a_restart_is_not_unsaved_after_the_next),
    Test::headless_only("a_diffs_file_that_changed_while_lapce_was_closed_is_marked", unsaved_diff::a_diffs_file_that_changed_while_lapce_was_closed_is_marked),
    Test::headless_only("a_tab_behind_a_diff_of_its_file_keeps_its_text_over_a_restart", unsaved_diff::a_tab_behind_a_diff_of_its_file_keeps_its_text_over_a_restart),
    Test::headless_only("a_session_of_an_older_lapce_has_no_text_of_a_diff", unsaved_diff::a_session_of_an_older_lapce_has_no_text_of_a_diff),
    Test::headless_only("a_file_looked_at_in_the_palette_is_asked_about", unsaved_diff::a_file_looked_at_in_the_palette_is_asked_about),
    Test::headless_only("a_diffs_file_looked_at_in_the_palette_is_asked_about", unsaved_diff::a_diffs_file_looked_at_in_the_palette_is_asked_about),
    Test::headless_only("a_diff_of_the_review_with_unsaved_text_asks_and_keeps_it_over_a_restart", unsaved_diff::a_diff_of_the_review_with_unsaved_text_asks_and_keeps_it_over_a_restart),
    Test::headless_only("a_file_typed_in_after_its_answer_is_asked_about_again", unsaved_diff::a_file_typed_in_after_its_answer_is_asked_about_again),
    Test::headless_only("a_diff_moved_while_it_is_asked_about_closes_from_its_new_group", unsaved_diff::a_diff_moved_while_it_is_asked_about_closes_from_its_new_group),
    Test::headless_only("a_files_tab_in_italics_with_unsaved_text_does_not_give_way", unsaved_diff::a_files_tab_in_italics_with_unsaved_text_does_not_give_way),
    Test::headless_only("an_untitled_files_text_is_there_after_a_restart_in_both_its_tabs", unsaved_diff::an_untitled_files_text_is_there_after_a_restart_in_both_its_tabs),
    Test::headless_only("a_diff_of_an_older_session_leaves_the_tab_behind_it_its_text", unsaved_diff::a_diff_of_an_older_session_leaves_the_tab_behind_it_its_text),
    Test::headless_only("a_diff_that_wraps_at_a_fixed_width_stands_level", diff::a_diff_that_wraps_at_a_fixed_width_stands_level),
    Test::headless_only("a_diff_that_does_not_wrap_has_the_rows_of_line_separators", diff::a_diff_that_does_not_wrap_has_the_rows_of_line_separators),
    Test::headless_only("a_diff_stays_level_over_lines_that_come_into_view", diff::a_diff_stays_level_over_lines_that_come_into_view),
    Test::headless_only("a_letter_in_a_diff_lays_out_no_line_far_away", diff::a_letter_in_a_diff_lays_out_no_line_far_away),
    Test::headless_only("a_diff_opens_without_a_layout_of_each_line", diff::a_diff_opens_without_a_layout_of_each_line),
    Test::headless_only("a_diff_in_a_tab_behind_another_is_not_laid_out_after_a_restart", diff::a_diff_in_a_tab_behind_another_is_not_laid_out_after_a_restart),
    Test::headless_only("a_file_that_the_head_does_not_have_keeps_it_when_that_is_told_late", diff::a_file_that_the_head_does_not_have_keeps_it_when_that_is_told_late),
    Test::headless_only("an_edit_that_leaves_the_rows_as_they_are_moves_the_first_line_too", diff::an_edit_that_leaves_the_rows_as_they_are_moves_the_first_line_too),
    Test::headless_only("a_zoomed_diff_keeps_its_first_line_at_another_width", diff::a_zoomed_diff_keeps_its_first_line_at_another_width),
    Test::headless_only("a_zoomed_diff_does_not_drift_over_many_widths", diff::a_zoomed_diff_does_not_drift_over_many_widths),
    Test::headless_only("a_diff_goes_back_to_the_row_it_was_at_within_a_line", diff::a_diff_goes_back_to_the_row_it_was_at_within_a_line),
    Test::headless_only("a_view_a_hair_off_a_rows_top_keeps_its_first_line", diff::a_view_a_hair_off_a_rows_top_keeps_its_first_line),
    Test::headless_only("a_file_that_the_head_does_not_have_keeps_its_first_line", diff::a_file_that_the_head_does_not_have_keeps_its_first_line),
    Test::headless_only("a_file_that_the_head_does_not_have_keeps_it_after_another_file", diff::a_file_that_the_head_does_not_have_keeps_it_after_another_file),
    Test::headless_only("a_file_whose_first_lines_are_gone_opens_at_the_top", diff::a_file_whose_first_lines_are_gone_opens_at_the_top),
    Test::headless_only("a_file_whose_first_lines_are_gone_opens_at_the_top_after_another", diff::a_file_whose_first_lines_are_gone_opens_at_the_top_after_another),
    Test::headless_only("a_deleted_file_opens_at_the_top_after_another", diff::a_deleted_file_opens_at_the_top_after_another),
    Test::headless_only("the_last_rows_are_reached_after_a_change_of_the_windows_height", diff::the_last_rows_are_reached_after_a_change_of_the_windows_height),
    Test::headless_only("a_diff_stays_level_over_changes_and_a_far_undo", diff::a_diff_stays_level_over_changes_and_a_far_undo),
    Test::headless_only("an_edit_above_the_view_leaves_its_first_line", diff::an_edit_above_the_view_leaves_its_first_line),
    Test::headless_only("a_step_over_hidden_lines_moves_the_whole_cursor", diff::a_step_over_hidden_lines_moves_the_whole_cursor),
    Test::headless_only("up_over_a_bar_goes_to_the_last_row_of_a_wrapped_line", diff::up_over_a_bar_goes_to_the_last_row_of_a_wrapped_line),
    Test::headless_only("a_click_far_down_a_hatched_area_goes_to_the_line_above_it", diff::a_click_far_down_a_hatched_area_goes_to_the_line_above_it),
    Test::headless_only("a_click_below_the_last_row_goes_to_the_last_shown_line", diff::a_click_below_the_last_row_goes_to_the_last_shown_line),
    Test::headless_only("a_caret_far_down_a_wrapped_line_comes_into_view", diff::a_caret_far_down_a_wrapped_line_comes_into_view),
    Test::headless_only("up_at_a_bar_with_wrapped_lines_above_scrolls_nothing", diff::up_at_a_bar_with_wrapped_lines_above_scrolls_nothing),
    Test::headless_only("an_undo_far_away_takes_both_sides_to_its_caret", diff::an_undo_far_away_takes_both_sides_to_its_caret),
    Test::headless_only("an_undo_far_away_on_the_left_takes_both_sides_to_its_caret", diff::an_undo_far_away_on_the_left_takes_both_sides_to_its_caret),
    Test::headless_only("the_changes_of_another_open_file_do_not_have_the_caret_of_the_first", diff::the_changes_of_another_open_file_do_not_have_the_caret_of_the_first),
    Test::headless_only("a_diff_has_its_bars_when_the_heads_text_comes_late", diff::a_diff_has_its_bars_when_the_heads_text_comes_late),
    Test::headless_only("a_second_file_in_a_diffs_tab_opens_as_the_first_did", diff::a_second_file_in_a_diffs_tab_opens_as_the_first_did),
    Test::headless_only("the_changes_of_a_file_that_is_open_already_have_their_bars", diff::the_changes_of_a_file_that_is_open_already_have_their_bars),
    Test::headless_only("a_bar_expands_after_an_edit_on_the_left_side_alone", diff::a_bar_expands_after_an_edit_on_the_left_side_alone),
    Test::headless_only("a_find_in_hidden_lines_shows_them", diff::a_find_in_hidden_lines_shows_them),
    Test::headless_only("a_selection_over_a_wrapped_diff_is_what_the_pointer_has_passed", diff::a_selection_over_a_wrapped_diff_is_what_the_pointer_has_passed),
    Test::headless_only("a_click_on_a_row_of_a_wrapped_diff_goes_to_that_row", diff::a_click_on_a_row_of_a_wrapped_diff_goes_to_that_row),
    Test::headless_only("up_and_down_go_through_every_row_of_a_wrapped_diff", diff::up_and_down_go_through_every_row_of_a_wrapped_diff),
    Test::headless_only("the_colour_of_a_changed_line_covers_all_its_rows", diff::the_colour_of_a_changed_line_covers_all_its_rows),
    Test::headless_only("a_bar_stands_under_the_last_row_of_a_wrapped_line", diff::a_bar_stands_under_the_last_row_of_a_wrapped_line),
    Test::headless_only("a_diff_without_wrapped_lines_has_a_row_for_each", diff::a_diff_without_wrapped_lines_has_a_row_for_each),
    Test::headless_only("a_jump_into_hidden_lines_out_of_view_goes_there", diff::a_jump_into_hidden_lines_out_of_view_goes_there),
    Test::headless_only("a_diff_keeps_its_first_line_at_other_line_heights", diff::a_diff_keeps_its_first_line_at_other_line_heights),
    Test::headless_only("a_diff_with_its_left_side_in_front_keeps_its_first_line_at_other_line_heights", diff::a_diff_with_its_left_side_in_front_keeps_its_first_line_at_other_line_heights),
    Test::headless_only("a_diff_stays_level_over_other_changes", diff::a_diff_stays_level_over_other_changes),
    Test::headless_only("a_diff_stays_level_over_any_change", diff::a_diff_stays_level_over_any_change),
    Test::headless_only("a_diff_has_a_row_for_an_empty_last_line_on_the_right", diff::a_diff_has_a_row_for_an_empty_last_line_on_the_right),
    Test::headless_only("a_diff_has_a_row_for_an_empty_last_line_on_the_left", diff::a_diff_has_a_row_for_an_empty_last_line_on_the_left),
    Test::headless_only("what_a_diff_shows_stays_shown_over_an_edit", diff::what_a_diff_shows_stays_shown_over_an_edit),
    Test::headless_only("a_jump_into_hidden_lines_shows_them", diff::a_jump_into_hidden_lines_shows_them),
    Test::headless_only("a_step_of_the_caret_goes_over_hidden_lines", diff::a_step_of_the_caret_goes_over_hidden_lines),
    Test::headless_only("a_diff_opens_with_the_caret_on_its_first_difference", diff::a_diff_opens_with_the_caret_on_its_first_difference),
    Test::headless_only(
        "a_narrow_settings_list_does_not_scroll_sideways",
        a_narrow_settings_list_does_not_scroll_sideways,
    ),
    Test::headless_only(
        "settings_controls_keep_their_widths_where_they_fit",
        settings_controls_keep_their_widths_where_they_fit,
    ),
    Test::headless_only(
        "an_open_settings_dropdown_list_is_as_wide_as_its_box",
        an_open_settings_dropdown_list_is_as_wide_as_its_box,
    ),
    Test::headless_only(
        "scroll_bar_handles_have_round_corners",
        scroll_bar_handles_have_round_corners,
    ),
    Test::headless_only(
        "a_scroll_bar_handle_changes_colour_under_the_pointer_in_a_dark_theme",
        a_scroll_bar_handle_changes_colour_under_the_pointer_in_a_dark_theme,
    ),
    Test::headless_only(
        "a_scroll_bar_handle_changes_colour_under_the_pointer_in_a_light_theme",
        a_scroll_bar_handle_changes_colour_under_the_pointer_in_a_light_theme,
    ),
    Test::headless_only(
        "a_deleted_file_with_no_unsaved_text_keeps_its_tabs_and_their_neighbours",
        a_deleted_file_with_no_unsaved_text_keeps_its_tabs_and_their_neighbours,
    ),
    Test::headless_only(
        "a_deleted_file_with_unsaved_text_keeps_its_tabs_and_their_undo",
        a_deleted_file_with_unsaved_text_keeps_its_tabs_and_their_undo,
    ),
    Test::headless_only(
        "saving_a_deleted_file_writes_it_again",
        saving_a_deleted_file_writes_it_again,
    ),
    Test::headless_only(
        "saving_a_file_whose_folder_was_deleted_writes_both_again",
        saving_a_file_whose_folder_was_deleted_writes_both_again,
    ),
    Test::headless_only(
        "a_deleted_file_outside_the_workspace_is_watched_again_once_saved",
        a_deleted_file_outside_the_workspace_is_watched_again_once_saved,
    ),
    Test::headless_only(
        "closing_a_deleted_file_and_saving_it_writes_and_closes_it",
        closing_a_deleted_file_and_saving_it_writes_and_closes_it,
    ),
    Test::headless_only(
        "closing_a_deleted_file_without_saving_closes_it",
        closing_a_deleted_file_without_saving_closes_it,
    ),
    Test::headless_only(
        "cancelling_the_close_of_a_deleted_file_keeps_it_over_a_restart",
        cancelling_the_close_of_a_deleted_file_keeps_it_over_a_restart,
    ),
    Test::headless_only(
        "unsaved_text_stays_and_is_marked_as_its_file_changes",
        unsaved_text_stays_and_is_marked_as_its_file_changes,
    ),
    Test::headless_only(
        "overwriting_a_changed_file_writes_lapces_text",
        overwriting_a_changed_file_writes_lapces_text,
    ),
    Test::headless_only(
        "using_the_disks_text_takes_one_undo_to_bring_lapces_back",
        using_the_disks_text_takes_one_undo_to_bring_lapces_back,
    ),
    Test::headless_only(
        "cancelling_the_question_leaves_both_texts",
        cancelling_the_question_leaves_both_texts,
    ),
    Test::headless_only(
        "a_second_change_while_the_question_stands_is_asked_about_too",
        a_second_change_while_the_question_stands_is_asked_about_too,
    ),
    Test::headless_only(
        "a_change_that_lapce_has_not_heard_of_is_asked_about",
        a_change_that_lapce_has_not_heard_of_is_asked_about,
    ),
    Test::headless_only(
        "a_change_under_the_old_time_is_asked_about",
        a_change_under_the_old_time_is_asked_about,
    ),
    Test::headless_only(
        "a_file_its_writer_holds_open_is_asked_about",
        a_file_its_writer_holds_open_is_asked_about,
    ),
    Test::headless_only(
        "an_undo_under_the_mark_does_not_take_the_disks_text",
        an_undo_under_the_mark_does_not_take_the_disks_text,
    ),
    Test::headless_only(
        "an_undo_under_the_mark_can_be_redone_after_the_file_was_gone",
        an_undo_under_the_mark_can_be_redone_after_the_file_was_gone,
    ),
    #[cfg(unix)]
    Test::headless_only("a_copy_that_stays_is_listed", a_copy_that_stays_is_listed),
    #[cfg(unix)]
    Test::headless_only("a_copy_that_a_save_removes_is_listed_no_more", a_copy_that_a_save_removes_is_listed_no_more),
    #[cfg(unix)]
    Test::headless_only("a_copy_that_the_person_removes_is_listed_no_more", a_copy_that_the_person_removes_is_listed_no_more),
    #[cfg(unix)]
    Test::headless_only("a_copy_open_in_a_tab", a_copy_open_in_a_tab),
    #[cfg(unix)]
    Test::headless_only(
        "autosave_goes_on_after_an_overwrite_that_broke_off",
        autosave_goes_on_after_an_overwrite_that_broke_off,
    ),
    Test::headless_only(
        "cancelling_a_save_that_formats_leaves_the_text_unformatted",
        cancelling_a_save_that_formats_leaves_the_text_unformatted,
    ),
    Test::headless_only(
        "an_autosave_that_is_refused_leaves_the_text_unformatted",
        an_autosave_that_is_refused_leaves_the_text_unformatted,
    ),
    Test::headless_only(
        "a_disk_that_has_lapces_text_already_is_not_asked_about",
        a_disk_that_has_lapces_text_already_is_not_asked_about,
    ),
    Test::headless_only(
        "autosave_neither_writes_nor_asks_over_a_changed_file",
        autosave_neither_writes_nor_asks_over_a_changed_file,
    ),
    Test::headless_only(
        "save_all_names_the_files_it_leaves_out",
        save_all_names_the_files_it_leaves_out,
    ),
    Test::headless_only(
        "closing_a_changed_file_and_overwriting_it_closes_the_tab",
        closing_a_changed_file_and_overwriting_it_closes_the_tab,
    ),
    Test::headless_only(
        "closing_a_changed_file_and_using_the_disks_text_closes_the_tab",
        closing_a_changed_file_and_using_the_disks_text_closes_the_tab,
    ),
    Test::headless_only(
        "closing_a_changed_file_and_cancelling_keeps_the_tab",
        closing_a_changed_file_and_cancelling_keeps_the_tab,
    ),
    Test::headless_only(
        "a_file_changed_while_lapce_was_closed_is_asked_about",
        a_file_changed_while_lapce_was_closed_is_asked_about,
    ),
    Test::headless_only(
        "a_file_that_stayed_the_same_over_a_restart_is_not_asked_about",
        a_file_that_stayed_the_same_over_a_restart_is_not_asked_about,
    ),
    Test::headless_only(
        "an_untitled_file_saved_once_is_asked_about_after_a_restart",
        an_untitled_file_saved_once_is_asked_about_after_a_restart,
    ),
    Test::headless_only(
        "text_typed_after_a_save_is_restored_unmarked",
        text_typed_after_a_save_is_restored_unmarked,
    ),
    Test::headless_only(
        "an_older_proxy_is_not_asked_before_a_save_formats",
        an_older_proxy_is_not_asked_before_a_save_formats,
    ),
    Test::headless_only(
        "a_session_of_an_older_lapce_has_no_mark",
        a_session_of_an_older_lapce_has_no_mark,
    ),
    Test::headless_only(
        "bytes_that_are_no_text_are_a_change_like_any_other",
        bytes_that_are_no_text_are_a_change_like_any_other,
    ),
    Test::headless_only(
        "a_deleted_file_back_with_other_text_is_marked_as_changed",
        a_deleted_file_back_with_other_text_is_marked_as_changed,
    ),
    Test::headless_only(
        "a_question_wraps_its_text_and_a_long_name",
        a_question_wraps_its_text_and_a_long_name,
    ),
    Test::headless_only(
        "a_message_wraps_a_long_path",
        a_message_wraps_a_long_path,
    ),
    Test::headless_only(
        "two_quick_clicks_on_the_x_close_two_messages",
        two_quick_clicks_on_the_x_close_two_messages,
    ),
    Test::headless_only(
        "two_quick_clicks_on_the_x_leave_the_third_message",
        two_quick_clicks_on_the_x_leave_the_third_message,
    ),
    Test::headless_only(
        "two_quick_clicks_on_the_terminals_plus_leave_the_panels_size",
        two_quick_clicks_on_the_terminals_plus_leave_the_panels_size,
    ),
    Test::headless_only(
        "two_quick_clicks_on_a_terminal_tabs_x_leave_the_panels_size",
        two_quick_clicks_on_a_terminal_tabs_x_leave_the_panels_size,
    ),
    Test::headless_only(
        "two_quick_clicks_on_the_last_terminal_tabs_x_leave_the_panels_size",
        two_quick_clicks_on_the_last_terminal_tabs_x_leave_the_panels_size,
    ),
    Test::headless_only(
        "a_double_click_on_a_terminals_title_maximizes_after_a_click_on_the_plus",
        a_double_click_on_a_terminals_title_maximizes_after_a_click_on_the_plus,
    ),
    Test::headless_only(
        "a_second_quick_click_on_a_terminal_tabs_x_leaves_the_panels_size",
        a_second_quick_click_on_a_terminal_tabs_x_leaves_the_panels_size,
    ),
    Test::headless_only(
        "a_double_click_on_the_terminals_header_maximizes_the_panel",
        a_double_click_on_the_terminals_header_maximizes_the_panel,
    ),
    Test::headless_only(
        "a_message_that_comes_between_two_clicks_stays",
        a_message_that_comes_between_two_clicks_stays,
    ),
    Test::headless_only(
        "a_double_click_on_a_messages_text_closes_that_one",
        a_double_click_on_a_messages_text_closes_that_one,
    ),
    Test::headless_only(
        "a_file_that_was_not_there_and_was_made_since_is_asked_about",
        a_file_that_was_not_there_and_was_made_since_is_asked_about,
    ),
    Test::headless_only(
        "a_renamed_file_keeps_its_mark_and_is_asked_about",
        a_renamed_file_keeps_its_mark_and_is_asked_about,
    ),
    Test::headless_only(
        "two_windows_on_one_folder_ask_about_each_others_saves",
        two_windows_on_one_folder_ask_about_each_others_saves,
    ),
    Test::headless_only(
        "fifty_saves_ask_nothing",
        fifty_saves_ask_nothing,
    ),
    Test::headless_only(
        "fifty_saves_of_mixed_line_endings_ask_nothing",
        fifty_saves_of_mixed_line_endings_ask_nothing,
    ),
    Test::headless_only(
        "saves_of_a_file_with_a_lone_carriage_return_ask_nothing",
        saves_of_a_file_with_a_lone_carriage_return_ask_nothing,
    ),
    Test::headless_only(
        "fifty_saves_with_autosave_and_format_on_save_ask_nothing",
        fifty_saves_with_autosave_and_format_on_save_ask_nothing,
    ),
    Test::headless_only("unsaved_text_of_a_file_on_disk_is_restored_unmarked", unsaved_text_of_a_file_on_disk_is_restored_unmarked),
    Test::headless_only("a_new_file_saved_and_deleted_is_marked_after_a_restart", a_new_file_saved_and_deleted_is_marked_after_a_restart),
    Test::headless_only("a_new_file_made_by_another_program_and_deleted_is_marked_after_a_restart", a_new_file_made_by_another_program_and_deleted_is_marked_after_a_restart),
    #[cfg(not(windows))]
    Test::headless_only("a_folder_moved_away_and_back_marks_and_unmarks_its_file", a_folder_moved_away_and_back_marks_and_unmarks_its_file),
    Test::headless_only("an_autosave_that_fails_again_after_a_save_says_so_again", an_autosave_that_fails_again_after_a_save_says_so_again),
    Test::headless_only(
        "autosave_does_not_write_a_deleted_file_again",
        autosave_does_not_write_a_deleted_file_again,
    ),
    Test::headless_only(
        "an_autosave_due_as_the_file_is_deleted_does_not_write_it",
        an_autosave_due_as_the_file_is_deleted_does_not_write_it,
    ),
    Test::headless_only(
        "a_deleted_file_that_comes_back_loses_its_mark",
        a_deleted_file_that_comes_back_loses_its_mark,
    ),
    Test::headless_only(
        "a_file_never_on_disk_is_not_marked_and_autosave_writes_it",
        a_file_never_on_disk_is_not_marked_and_autosave_writes_it,
    ),
    Test::headless_only(
        "a_file_lapce_deleted_keeps_only_the_tabs_with_unsaved_text",
        a_file_lapce_deleted_keeps_only_the_tabs_with_unsaved_text,
    ),
    Test::both(
        "a_folder_of_a_repository_lists_all_changes_where_they_are",
        a_folder_of_a_repository_lists_all_changes_where_they_are,
    ),
    Test::headless_only(
        "a_commit_of_a_folder_of_a_repository_clears_the_list",
        a_commit_of_a_folder_of_a_repository_clears_the_list,
    ),
    Test::headless_only(
        "a_commit_in_a_terminal_above_the_opened_folder_clears_the_list",
        a_commit_in_a_terminal_above_the_opened_folder_clears_the_list,
    ),
    Test::headless_only(
        "a_commit_in_a_terminal_in_a_worktree_clears_the_list",
        a_commit_in_a_terminal_in_a_worktree_clears_the_list,
    ),
    Test::headless_only(
        "a_branch_made_in_a_terminal_above_the_opened_folder_is_offered",
        a_branch_made_in_a_terminal_above_the_opened_folder_is_offered,
    ),
    Test::headless_only(
        "an_open_file_above_the_opened_folder_written_by_another_program_is_listed",
        an_open_file_above_the_opened_folder_written_by_another_program_is_listed,
    ),
    Test::headless_only(
        "a_checkout_in_a_folder_of_a_repository_shows_the_branch",
        a_checkout_in_a_folder_of_a_repository_shows_the_branch,
    ),
    Test::headless_only(
        "a_save_above_the_folder_of_a_repository_is_listed",
        a_save_above_the_folder_of_a_repository_is_listed,
    ),
    Test::headless_only(
        "a_discard_outside_the_folder_of_a_repository_takes_its_row",
        a_discard_outside_the_folder_of_a_repository_takes_its_row,
    ),
    #[cfg(target_os = "linux")]
    Test::headless_only(
        "a_discard_of_a_new_file_above_the_opened_folder_trashes_that_file",
        a_discard_of_a_new_file_above_the_opened_folder_trashes_that_file,
    ),
    #[cfg(target_os = "linux")]
    Test::inner(
        "inner_discards_a_new_file_above_the_opened_folder",
        inner_discards_a_new_file_above_the_opened_folder,
    ),
    Test::both(
        "a_renamed_file_goes_by_its_new_name_and_tells_the_old",
        a_renamed_file_goes_by_its_new_name_and_tells_the_old,
    ),
    Test::both(
        "a_renamed_files_changes_are_those_since_the_old_file",
        a_renamed_files_changes_are_those_since_the_old_file,
    ),
    Test::headless_only(
        "a_renamed_files_tooltip_tells_the_old_name",
        a_renamed_files_tooltip_tells_the_old_name,
    ),
    Test::headless_only(
        "a_refused_commit_keeps_its_message_and_undo_does_not_bring_a_made_ones_back",
        a_refused_commit_keeps_its_message_and_undo_does_not_bring_a_made_ones_back,
    ),
    Test::headless_only(
        "a_second_commit_before_the_first_is_made_is_not_sent",
        a_second_commit_before_the_first_is_made_is_not_sent,
    ),
    Test::headless_only(
        "what_is_typed_while_a_commit_is_made_stays",
        what_is_typed_while_a_commit_is_made_stays,
    ),
    Test::headless_only(
        "a_commit_of_a_renamed_file_has_both_its_names",
        a_commit_of_a_renamed_file_has_both_its_names,
    ),
    #[cfg(target_os = "linux")]
    Test::headless_only(
        "a_discard_of_a_rename_trashes_the_new_file_and_restores_the_old",
        a_discard_of_a_rename_trashes_the_new_file_and_restores_the_old,
    ),
    #[cfg(target_os = "linux")]
    Test::inner(
        "inner_discards_a_rename",
        inner_discards_a_rename,
    ),
    #[cfg(target_os = "linux")]
    Test::headless_only(
        "a_discard_of_a_rename_keeps_a_file_written_at_the_old_path_since",
        a_discard_of_a_rename_keeps_a_file_written_at_the_old_path_since,
    ),
    #[cfg(target_os = "linux")]
    Test::inner(
        "inner_discards_a_rename_with_the_old_path_taken",
        inner_discards_a_rename_with_the_old_path_taken,
    ),
    #[cfg(target_os = "linux")]
    Test::headless_only(
        "a_discard_of_a_rename_does_nothing_if_the_new_file_cannot_go_to_the_trash",
        a_discard_of_a_rename_does_nothing_if_the_new_file_cannot_go_to_the_trash,
    ),
    #[cfg(target_os = "linux")]
    Test::inner(
        "inner_discards_a_rename_without_a_trash",
        inner_discards_a_rename_without_a_trash,
    ),
    #[cfg(target_os = "linux")]
    Test::headless_only(
        "a_file_that_cannot_go_to_the_trash_keeps_its_tab_and_says_so",
        a_file_that_cannot_go_to_the_trash_keeps_its_tab_and_says_so,
    ),
    Test::headless_only(
        "a_diff_tab_of_a_deleted_file_stays",
        a_diff_tab_of_a_deleted_file_stays,
    ),
    Test::headless_only(
        "the_palettes_preview_of_a_deleted_file_goes_on",
        the_palettes_preview_of_a_deleted_file_goes_on,
    ),
    Test::headless_only("a_theme_whose_uninstall_fails_during_its_update_can_be_updated_again", a_theme_whose_uninstall_fails_during_its_update_can_be_updated_again),
    Test::headless_only(
        "uninstall_leaves_a_theme_plugin_outside_the_plugins_folder",
        uninstall_leaves_a_theme_plugin_outside_the_plugins_folder,
    ),
    Test::headless_only(
        "a_plugin_off_for_a_workspace_starts_when_it_is_on_and_can_be_uninstalled",
        a_plugin_off_for_a_workspace_starts_when_it_is_on_and_can_be_uninstalled,
    ),
    Test::headless_only(
        "a_plugin_that_stops_is_told_once",
        a_plugin_that_stops_is_told_once,
    ),
    Test::headless_only(
        "a_plugin_that_does_not_start_is_told_once",
        a_plugin_that_does_not_start_is_told_once,
    ),
    Test::headless_only(
        "a_plugin_that_cannot_be_downloaded_is_told_and_can_be_installed_again",
        a_plugin_that_cannot_be_downloaded_is_told_and_can_be_installed_again,
    ),
    Test::headless_only(
        "a_git_stash_and_its_pop_keep_the_tabs_and_their_text",
        a_git_stash_and_its_pop_keep_the_tabs_and_their_text,
    ),
    Test::headless_only(
        "a_save_that_fails_says_so_and_the_file_stays_changed",
        a_save_that_fails_says_so_and_the_file_stays_changed,
    ),
    Test::headless_only(
        "an_autosave_that_keeps_failing_says_so_once",
        an_autosave_that_keeps_failing_says_so_once,
    ),
    Test::headless_only(
        "the_keys_that_close_a_file_close_tabs_without_an_editor",
        the_keys_that_close_a_file_close_tabs_without_an_editor,
    ),
    Test::headless_only(
        "typing_goes_on_after_the_theme_color_settings_are_closed",
        typing_goes_on_after_the_theme_color_settings_are_closed,
    ),
    Test::headless_only(
        "the_colours_keep_up_with_typing",
        the_colours_keep_up_with_typing,
    ),
    Test::headless_only(
        "twenty_letters_leave_nobody_behind_who_holds_the_document",
        twenty_letters_leave_nobody_behind_who_holds_the_document,
    ),
    Test::headless_only(
        "a_file_deleted_outside_is_marked_with_the_theme_color_settings_closed_before",
        a_file_deleted_outside_is_marked_with_the_theme_color_settings_closed_before,
    ),
    Test::headless_only(
        "files_close_and_are_renamed_with_the_theme_color_settings_closed_before",
        files_close_and_are_renamed_with_the_theme_color_settings_closed_before,
    ),
    Test::headless_only(
        "a_panic_of_a_normally_started_lapce_leaves_its_backtrace",
        a_panic_of_a_normally_started_lapce_leaves_its_backtrace,
    ),
    #[cfg(target_os = "macos")]
    Test::headless_only(
        "a_lapce_started_by_launchd_goes_on_in_its_process",
        a_lapce_started_by_launchd_goes_on_in_its_process,
    ),
    Test::headless_only(
        "a_job_that_panics_leaves_a_crash_file_and_lapce_goes_on",
        a_job_that_panics_leaves_a_crash_file_and_lapce_goes_on,
    ),
    Test::headless_only(
        "a_crash_file_has_the_message_whatever_its_type",
        a_crash_file_has_the_message_whatever_its_type,
    ),
    Test::headless_only(
        "a_later_run_names_the_function_at_an_address_in_a_crash_file",
        a_later_run_names_the_function_at_an_address_in_a_crash_file,
    ),
    Test::headless_only(
        "an_abort_leaves_the_first_message_in_the_crash_file",
        an_abort_leaves_the_first_message_in_the_crash_file,
    ),
    Test::headless_only(
        "two_panics_share_a_crash_file_which_takes_twenty",
        two_panics_share_a_crash_file_which_takes_twenty,
    ),
    Test::headless_only(
        "a_panic_on_the_main_thread_waits_for_the_notice_of_an_earlier_one",
        a_panic_on_the_main_thread_waits_for_the_notice_of_an_earlier_one,
    ),
    Test::headless_only(
        "a_later_start_leaves_a_crash_file_as_it_was",
        a_later_start_leaves_a_crash_file_as_it_was,
    ),
    Test::headless_only(
        "the_newest_ten_crash_files_stay_and_no_other_file_goes",
        the_newest_ten_crash_files_stay_and_no_other_file_goes,
    ),
    Test::headless_only(
        "with_no_crash_file_the_message_and_backtrace_go_to_stderr",
        with_no_crash_file_the_message_and_backtrace_go_to_stderr,
    ),
    Test::headless_only(
        "a_panic_that_is_caught_as_an_error_leaves_no_crash_file",
        a_panic_that_is_caught_as_an_error_leaves_no_crash_file,
    ),
    Test::headless_only(
        "save_all_over_a_closed_editor_saves_the_others_and_does_not_panic",
        save_all_over_a_closed_editor_saves_the_others_and_does_not_panic,
    ),
    Test::headless_only(
        "lapce_starts_with_no_file_for_its_output",
        lapce_starts_with_no_file_for_its_output,
    ),
    Test::headless_only(
        "a_plugin_that_does_not_fit_is_an_error_and_no_panic",
        a_plugin_that_does_not_fit_is_an_error_and_no_panic,
    ),
    #[cfg(feature = "automation")]
    Test::headless_only(
        "under_automation_a_crash_shows_no_notice",
        under_automation_a_crash_shows_no_notice,
    ),
    #[cfg(all(unix, not(target_os = "macos")))]
    Test::headless_only(
        "a_crash_notice_goes_to_notify_send",
        a_crash_notice_goes_to_notify_send,
    ),
    #[cfg(unix)]
    Test::headless_only(
        "a_file_in_a_linked_workspace_takes_another_programs_text",
        a_file_in_a_linked_workspace_takes_another_programs_text,
    ),
    #[cfg(unix)]
    Test::headless_only(
        "a_linked_file_takes_the_text_written_to_its_target",
        a_linked_file_takes_the_text_written_to_its_target,
    ),
    Test::headless_only(
        "a_file_outside_the_workspace_that_is_replaced_twice_is_read_twice",
        a_file_outside_the_workspace_that_is_replaced_twice_is_read_twice,
    ),
    Test::headless_only(
        "renaming_an_open_file_keeps_its_editors_and_a_restart_opens_it",
        renaming_an_open_file_keeps_its_editors_and_a_restart_opens_it,
    ),
    Test::headless_only(
        "a_renamed_file_can_be_undone_and_saved_each_time",
        a_renamed_file_can_be_undone_and_saved_each_time,
    ),
    Test::headless_only(
        "a_renamed_file_opened_from_the_explorer_is_the_same_one",
        a_renamed_file_opened_from_the_explorer_is_the_same_one,
    ),
    Test::headless_only(
        "a_new_file_under_the_old_name_is_another_file",
        a_new_file_under_the_old_name_is_another_file,
    ),
    Test::headless_only(
        "another_programs_text_reaches_a_renamed_file",
        another_programs_text_reaches_a_renamed_file,
    ),
    Test::headless_only(
        "the_files_of_a_renamed_folder_are_the_same_ones",
        the_files_of_a_renamed_folder_are_the_same_ones,
    ),
    Test::headless_only(
        "an_untitled_file_is_the_same_one_once_saved",
        an_untitled_file_is_the_same_one_once_saved,
    ),
    Test::headless_only(
        "autosave_writes_a_renamed_file_under_its_new_name",
        autosave_writes_a_renamed_file_under_its_new_name,
    ),
    Test::headless_only(
        "a_rename_to_the_name_of_a_closed_file_takes_its_place",
        a_rename_to_the_name_of_a_closed_file_takes_its_place,
    ),
    Test::headless_only(
        "a_rename_to_the_name_of_an_open_file_is_refused",
        a_rename_to_the_name_of_an_open_file_is_refused,
    ),
    Test::headless_only(
        "a_rename_that_fails_changes_nothing",
        a_rename_that_fails_changes_nothing,
    ),
    #[cfg(unix)]
    Test::headless_only(
        "a_file_renamed_in_a_linked_workspace_stays_in_it",
        a_file_renamed_in_a_linked_workspace_stays_in_it,
    ),
    Test::headless_only(
        "a_language_server_is_told_of_a_rename_as_a_close_and_an_open",
        a_language_server_is_told_of_a_rename_as_a_close_and_an_open,
    ),
    Test::headless_only(
        "a_closed_file_that_changed_shows_its_new_text_when_opened_again",
        a_closed_file_that_changed_shows_its_new_text_when_opened_again,
    ),
    Test::headless_only("a_tab_behind_another_is_where_it_was_after_a_restart", crate::kept_places::a_tab_behind_another_is_where_it_was_after_a_restart),
    Test::headless_only("a_tab_that_was_not_looked_at_is_where_it_was_after_two_restarts", crate::kept_places::a_tab_that_was_not_looked_at_is_where_it_was_after_two_restarts),
    Test::headless_only("a_folder_with_a_slash_at_its_end_is_the_same_folder", crate::kept_places::a_folder_with_a_slash_at_its_end_is_the_same_folder),
    Test::headless_only("a_file_in_front_with_its_caret_above_is_where_it_was_after_a_restart", crate::kept_places::a_file_in_front_with_its_caret_above_is_where_it_was_after_a_restart),
    Test::headless_only("a_file_in_front_with_its_caret_in_view_is_where_it_was_after_a_restart", crate::kept_places::a_file_in_front_with_its_caret_in_view_is_where_it_was_after_a_restart),
    Test::headless_only("a_file_in_front_with_its_caret_below_is_where_it_was_after_a_restart", crate::kept_places::a_file_in_front_with_its_caret_below_is_where_it_was_after_a_restart),
    Test::headless_only("a_wrapped_file_with_its_caret_above_is_where_it_was_after_a_restart", crate::kept_places::a_wrapped_file_with_its_caret_above_is_where_it_was_after_a_restart),
    Test::headless_only("a_wrapped_file_with_its_caret_in_view_is_where_it_was_after_a_restart", crate::kept_places::a_wrapped_file_with_its_caret_in_view_is_where_it_was_after_a_restart),
    Test::headless_only("a_wrapped_file_with_its_caret_below_is_where_it_was_after_a_restart", crate::kept_places::a_wrapped_file_with_its_caret_below_is_where_it_was_after_a_restart),
    Test::headless_only("a_wrapped_file_at_its_top_is_there_after_a_restart", crate::kept_places::a_wrapped_file_at_its_top_is_there_after_a_restart),
    Test::headless_only("a_wrapped_file_in_a_split_is_where_it_was_after_a_restart", crate::kept_places::a_wrapped_file_in_a_split_is_where_it_was_after_a_restart),
    Test::headless_only("a_wrapped_file_behind_another_is_where_it_was_after_two_restarts", crate::kept_places::a_wrapped_file_behind_another_is_where_it_was_after_two_restarts),
    Test::headless_only("a_jump_back_shows_its_caret_after_lines_came_in_above", crate::kept_places::a_jump_back_shows_its_caret_after_lines_came_in_above),
    Test::headless_only("a_jump_back_and_forward_leads_to_the_same_lines_after_edits", crate::kept_places::a_jump_back_and_forward_leads_to_the_same_lines_after_edits),
    Test::headless_only("a_jump_back_and_forward_in_a_tab_group_leads_to_the_same_lines_after_edits", crate::kept_places::a_jump_back_and_forward_in_a_tab_group_leads_to_the_same_lines_after_edits),
    Test::headless_only("the_places_to_go_back_to_return_with_a_text_that_was_taken_away", crate::kept_places::the_places_to_go_back_to_return_with_a_text_that_was_taken_away),
    Test::headless_only("a_file_changed_while_lapce_was_closed_opens_near_where_it_was", crate::kept_places::a_file_changed_while_lapce_was_closed_opens_near_where_it_was),
    Test::headless_only("a_wrapped_file_closed_with_its_caret_above_opens_where_it_was", crate::kept_places::a_wrapped_file_closed_with_its_caret_above_opens_where_it_was),
    Test::headless_only("a_wrapped_file_closed_with_its_caret_below_opens_where_it_was", crate::kept_places::a_wrapped_file_closed_with_its_caret_below_opens_where_it_was),
    Test::headless_only("a_wrapped_file_closed_behind_another_opens_where_it_was", crate::kept_places::a_wrapped_file_closed_behind_another_opens_where_it_was),
    Test::headless_only("a_new_window_knows_its_place_before_it_is_moved", crate::kept_places::a_new_window_knows_its_place_before_it_is_moved),
    Test::headless_only("what_a_menu_opens_has_the_keys", crate::kept_places::what_a_menu_opens_has_the_keys),
    Test::headless_only("a_rename_over_files_leaves_you_where_you_were", crate::kept_places::a_rename_over_files_leaves_you_where_you_were),
    Test::headless_only("the_tab_strip_follows_a_file_that_opens", the_tab_strip_follows_a_file_that_opens),
    Test::headless_only("the_tab_strip_stays_as_the_front_tab_grows_out_of_sight_to_the_right", the_tab_strip_stays_as_the_front_tab_grows_out_of_sight_to_the_right),
    Test::headless_only("the_tab_strip_stays_as_the_front_tab_grows_out_of_sight_to_the_left", the_tab_strip_stays_as_the_front_tab_grows_out_of_sight_to_the_left),
    Test::headless_only("the_tab_strip_stays_as_a_tab_before_the_front_one_closes", the_tab_strip_stays_as_a_tab_before_the_front_one_closes),
    Test::headless_only("the_tab_strip_stays_as_a_file_opens_at_a_place_in_view", the_tab_strip_stays_as_a_file_opens_at_a_place_in_view),
    Test::headless_only("the_tab_strip_follows_a_file_that_takes_a_previews_place", the_tab_strip_follows_a_file_that_takes_a_previews_place),
    Test::headless_only("the_tab_strip_is_at_the_front_tab_after_a_restart", the_tab_strip_is_at_the_front_tab_after_a_restart),
    Test::headless_only(
        "a_file_moved_by_a_name_with_dots_is_the_same_one",
        a_file_moved_by_a_name_with_dots_is_the_same_one,
    ),
    Test::headless_only(
        "an_edit_on_its_way_as_the_file_is_renamed_is_not_lost",
        an_edit_on_its_way_as_the_file_is_renamed_is_not_lost,
    ),
    Test::headless_only(
        "a_diff_tab_of_a_renamed_file_goes_on",
        a_diff_tab_of_a_renamed_file_goes_on,
    ),
    Test::headless_only(
        "going_back_and_forward_leads_to_a_renamed_file",
        going_back_and_forward_leads_to_a_renamed_file,
    ),
    Test::headless_only(
        "an_error_of_no_width_has_a_mark_and_is_listed",
        an_error_of_no_width_has_a_mark_and_is_listed,
    ),
    Test::headless_only(
        "previous_error_goes_from_each_to_the_one_before",
        previous_error_goes_from_each_to_the_one_before,
    ),
    Test::headless_only(
        "a_workspace_symbol_is_found_and_gone_to",
        a_workspace_symbol_is_found_and_gone_to,
    ),
    Test::headless_only(
        "toggle_inlay_hints_writes_the_setting",
        toggle_inlay_hints_writes_the_setting,
    ),
    Test::headless_only(
        "the_remote_url_of_the_active_file_is_copied",
        the_remote_url_of_the_active_file_is_copied,
    ),
    Test::headless_only(
        "discard_file_changes_restores_the_active_file",
        discard_file_changes_restores_the_active_file,
    ),
    Test::headless_only(
        "discard_file_changes_asks_for_unsaved_text_first",
        discard_file_changes_asks_for_unsaved_text_first,
    ),
    Test::headless_only(
        "the_old_text_of_a_diff_is_of_the_active_file_too",
        the_old_text_of_a_diff_is_of_the_active_file_too,
    ),
    #[cfg(target_os = "linux")]
    Test::headless_only(
        "discard_file_changes_of_a_new_name_keeps_its_unsaved_text_in_the_tab",
        discard_file_changes_of_a_new_name_keeps_its_unsaved_text_in_the_tab,
    ),
    #[cfg(target_os = "linux")]
    Test::inner(
        "inner_discards_an_active_new_file",
        inner_discards_an_active_new_file,
    ),
    #[cfg(target_os = "linux")]
    Test::inner(
        "inner_discards_an_active_renamed_file",
        inner_discards_an_active_renamed_file,
    ),
    Test::headless_only(
        "discard_file_changes_tells_of_a_file_without_a_change",
        discard_file_changes_tells_of_a_file_without_a_change,
    ),
    Test::headless_only(
        "next_error_goes_from_each_to_the_next",
        next_error_goes_from_each_to_the_next,
    ),
    Test::headless_only(
        "next_error_goes_by_the_place_after_an_edit",
        next_error_goes_by_the_place_after_an_edit,
    ),
    Test::headless_only(
        "each_error_has_its_place_and_its_line",
        each_error_has_its_place_and_its_line,
    ),
    Test::headless_only(
        "a_new_message_at_the_same_place_is_shown",
        a_new_message_at_the_same_place_is_shown,
    ),
    Test::headless_only(
        "every_counted_error_of_a_file_is_listed",
        every_counted_error_of_a_file_is_listed,
    ),
    Test::headless_only(
        "every_counted_error_of_an_unended_line_is_listed",
        every_counted_error_of_an_unended_line_is_listed,
    ),
    Test::headless_only(
        "every_counted_error_of_an_empty_file_is_listed",
        every_counted_error_of_an_empty_file_is_listed,
    ),
    Test::headless_only(
        "an_error_of_no_width_leads_to_its_own_place",
        an_error_of_no_width_leads_to_its_own_place,
    ),
    Test::headless_only(
        "a_renamed_files_problems_are_those_of_its_new_name",
        a_renamed_files_problems_are_those_of_its_new_name,
    ),
    Test::headless_only(
        "a_breakpoint_moves_with_its_file",
        a_breakpoint_moves_with_its_file,
    ),
    Test::headless_only(
        "a_breakpoint_stays_on_its_line_when_lines_come_in_above_it",
        a_breakpoint_stays_on_its_line_when_lines_come_in_above_it,
    ),
    Test::headless_only(
        "a_breakpoint_stays_on_a_line_that_is_written_anew",
        a_breakpoint_stays_on_a_line_that_is_written_anew,
    ),
    Test::headless_only(
        "a_click_beside_a_line_number_sets_a_breakpoint_and_takes_it_away",
        breakpoints::a_click_beside_a_line_number_sets_a_breakpoint_and_takes_it_away,
    ),
    Test::headless_only(
        "a_click_beside_a_scrolled_line_is_for_that_line",
        breakpoints::a_click_beside_a_scrolled_line_is_for_that_line,
    ),
    Test::headless_only(
        "a_breakpoint_out_of_view_has_no_mark_at_the_first_line",
        breakpoints::a_breakpoint_out_of_view_has_no_mark_at_the_first_line,
    ),
    Test::headless_only(
        "a_click_on_a_code_lens_beside_a_line_number_lists_its_commands",
        breakpoints::a_click_on_a_code_lens_beside_a_line_number_lists_its_commands,
    ),
    Test::headless_only(
        "toggle_breakpoint_is_a_command_for_the_carets_line",
        breakpoints::toggle_breakpoint_is_a_command_for_the_carets_line,
    ),
    Test::headless_only(
        "toggle_breakpoint_does_nothing_on_the_old_side_of_a_diff",
        breakpoints::toggle_breakpoint_does_nothing_on_the_old_side_of_a_diff,
    ),
    Test::headless_only(
        "a_click_on_the_light_bulb_beside_a_line_number_lists_its_actions",
        breakpoints::a_click_on_the_light_bulb_beside_a_line_number_lists_its_actions,
    ),
    Test::headless_only(
        "the_light_bulb_stays_at_its_row_as_lines_above_are_wrapped",
        breakpoints::the_light_bulb_stays_at_its_row_as_lines_above_are_wrapped,
    ),
    Test::headless_only(
        "a_click_beside_a_line_of_a_folded_diff_is_for_that_line",
        breakpoints::a_click_beside_a_line_of_a_folded_diff_is_for_that_line,
    ),
    Test::headless_only(
        "a_new_extension_gives_a_file_another_language",
        a_new_extension_gives_a_file_another_language,
    ),
    Test::headless_only(
        "an_untitled_file_is_not_saved_onto_an_open_one",
        an_untitled_file_is_not_saved_onto_an_open_one,
    ),
    Test::headless_only(
        "an_untitled_file_that_cannot_be_saved_stays_untitled",
        an_untitled_file_that_cannot_be_saved_stays_untitled,
    ),
    Test::headless_only(
        "going_back_and_forward_in_a_tab_group_leads_to_a_renamed_file",
        going_back_and_forward_in_a_tab_group_leads_to_a_renamed_file,
    ),
    Test::headless_only(
        "renaming_a_file_with_unsaved_text_keeps_it_over_a_restart",
        renaming_a_file_with_unsaved_text_keeps_it_over_a_restart,
    ),
    Test::headless_only(
        "the_unsaved_files_of_a_renamed_folder_are_the_same_ones",
        the_unsaved_files_of_a_renamed_folder_are_the_same_ones,
    ),
    Test::headless_only(
        "a_moved_file_keeps_its_unsaved_text",
        a_moved_file_keeps_its_unsaved_text,
    ),
    #[cfg(unix)]
    Test::headless_only(
        "a_file_renamed_in_a_linked_workspace_keeps_its_unsaved_text",
        a_file_renamed_in_a_linked_workspace_keeps_its_unsaved_text,
    ),
    Test::headless_only(
        "a_renamed_file_that_is_deleted_is_marked",
        a_renamed_file_that_is_deleted_is_marked,
    ),
    Test::headless_only(
        "an_untitled_file_deleted_after_its_first_save_is_marked",
        an_untitled_file_deleted_after_its_first_save_is_marked,
    ),
    Test::headless_only(
        "a_group_that_moves_up_two_splits_can_still_be_resized",
        a_group_that_moves_up_two_splits_can_still_be_resized,
    ),
    Test::headless_only(
        "each_split_of_a_file_keeps_its_caret_over_a_restart",
        each_split_of_a_file_keeps_its_caret_over_a_restart,
    ),
    Test::headless_only(
        "each_split_of_unsaved_text_keeps_its_caret_over_a_restart",
        each_split_of_unsaved_text_keeps_its_caret_over_a_restart,
    ),
    Test::headless_only(
        "an_edit_on_its_way_as_an_untitled_file_is_saved_is_saved_too",
        an_edit_on_its_way_as_an_untitled_file_is_saved_is_saved_too,
    ),
    Test::headless_only("an_untitled_file_saved_once_and_deleted_is_marked_after_a_restart", an_untitled_file_saved_once_and_deleted_is_marked_after_a_restart),
    Test::headless_only("a_server_is_told_the_language_of_the_new_name", a_server_is_told_the_language_of_the_new_name),
    Test::headless_only(
        "a_hover_is_asked_for_where_the_pointer_rests",
        a_hover_is_asked_for_where_the_pointer_rests,
    ),
    Test::headless_only(
        "a_hover_box_goes_when_a_preview_takes_another_file",
        a_hover_box_goes_when_a_preview_takes_another_file,
    ),
    Test::headless_only(
        "a_hover_box_stays_while_another_split_changes",
        a_hover_box_stays_while_another_split_changes,
    ),
    Test::headless_only(
        "a_late_answer_opens_no_hover_box",
        a_late_answer_opens_no_hover_box,
    ),
    Test::headless_only(
        "a_hover_box_goes_when_its_file_is_no_longer_in_front",
        a_hover_box_goes_when_its_file_is_no_longer_in_front,
    ),
    Test::headless_only(
        "a_hover_box_shows_over_a_diff",
        a_hover_box_shows_over_a_diff,
    ),
    Test::headless_only(
        "a_setting_is_written_half_a_second_after_the_last_key",
        a_setting_is_written_half_a_second_after_the_last_key,
    ),
    Test::headless_only(
        "a_save_evens_the_line_endings_out",
        a_save_evens_the_line_endings_out,
    ),
    Test::headless_only(
        "changes_just_before_a_folder_is_renamed_are_taken",
        changes_just_before_a_folder_is_renamed_are_taken,
    ),
    #[cfg(unix)]
    Test::headless_only(
        "a_rename_that_fails_on_the_disk_keeps_the_file_watched",
        a_rename_that_fails_on_the_disk_keeps_the_file_watched,
    ),
];

fn the_explorer_lists_the_fixtures_files() {
    let mut lapce = Lapce::start(
        Fixture::new()
            .file("a.txt", "alpha\n")
            .file("b.txt", "beta\n"),
    );
    lapce.settle();
    let outline = lapce.snapshot();
    assert!(
        has_node(&outline, "Label value=\"a.txt\"")
            && has_node(&outline, "Label value=\"b.txt\""),
        "the explorer lists a.txt and b.txt; outline:\n{outline}"
    );
}

fn new_window_opens_a_second_window() {
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    lapce.settle();
    assert_eq!(lapce.windows().len(), 1, "windows at start");
    lapce.run_command("New Window");
    assert_eq!(lapce.windows().len(), 2, "windows after New Window");
}

/// Another program's write in two steps, 10 ms apart: the file is emptied and then written.
fn a_file_emptied_and_then_written_by_another_program_is_one_change() {
    use std::{io::Write, time::Instant};
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\nbeta\n"));
    open_confirmed(&mut lapce, "a.txt");
    lapce.focus_editor();
    let path = lapce.fixture.workspace().join("a.txt");
    let editor = |lapce: &Lapce| {
        lapce.with_app(|app| {
            use floem::reactive::{SignalGet, SignalWith};
            let tab = app.active_window_tab().unwrap();
            let editor = tab.main_split.active_editor.get_untracked().unwrap();
            (
                editor.doc().buffer.with_untracked(|b| b.to_string()),
                editor.cursor().with_untracked(|c| c.offset()),
            )
        })
    };
    // A machine that stalls between the steps makes them two changes, and the try is void.
    let (start, held): (_, &[&str]) = match cfg!(target_os = "macos") {
        true => ("ArrowUp", &["meta"]),
        false => ("Home", &["ctrl"]),
    };
    for n in 0.. {
        lapce.press_key(start, held);
        lapce.press_key("ArrowRight", &[]);
        lapce.press_key("ArrowRight", &[]);
        lapce.settle();
        let (before, caret) = editor(&lapce);
        assert_eq!(caret, 2);
        let after = format!("alpha\nnumber {n}\n");
        let start = Instant::now();
        let mut file = std::fs::File::create(&path).unwrap();
        std::thread::sleep(Duration::from_millis(10));
        file.write_all(after.as_bytes()).unwrap();
        drop(file);
        let stalled = start.elapsed() > Duration::from_millis(30);
        lapce.wait_for("the new text", |o| {
            has_node(o, &format!("MultilineTextInput value={after:?}"))
        });
        if stalled {
            continue;
        }
        assert_eq!(editor(&lapce), (after, 2), "the caret stays");
        lapce.press_command_key("z", &[]);
        lapce.settle();
        assert_eq!(editor(&lapce).0, before, "after one undo");
        break;
    }
}

/// Waits until each of `files`, by the path it was opened under, shows `text`.
#[cfg(unix)]
fn wait_for_text(lapce: &mut Lapce, files: &[std::path::PathBuf], text: &str) {
    let shown = |lapce: &Lapce| {
        let files = files.to_vec();
        lapce.with_app(move |app| {
            use floem::reactive::SignalWith;
            let docs = app.active_window_tab().unwrap().main_split.docs;
            let text = |file| {
                docs.with_untracked(|docs| {
                    let doc = docs.get(file)?;
                    Some(doc.buffer.with_untracked(|b| b.to_string()))
                })
            };
            files.iter().map(text).collect::<Vec<_>>()
        })
    };
    let started = std::time::Instant::now();
    loop {
        lapce.settle();
        let shown = shown(lapce);
        if shown.iter().all(|shown| shown.as_deref() == Some(text)) {
            return;
        }
        assert!(started.elapsed() < Duration::from_secs(20), "{shown:?}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[cfg(unix)]
fn a_file_in_a_linked_workspace_takes_another_programs_text() {
    let fixture = Fixture::new().file("a.txt", "alpha\n");
    let linked = fixture.workspace().to_path_buf();
    let real = fixture.profile().join("workspace");
    std::fs::rename(&linked, &real).unwrap();
    std::os::unix::fs::symlink(&real, &linked).unwrap();
    let mut lapce = Lapce::start(fixture);
    open_confirmed(&mut lapce, "a.txt");
    for text in ["beta\n", "gamma\n"] {
        std::fs::write(real.join("a.txt"), text).unwrap();
        wait_for_text(&mut lapce, &[linked.join("a.txt")], text);
    }
}

#[cfg(unix)]
fn a_linked_file_takes_the_text_written_to_its_target() {
    let fixture = Fixture::new().file("a.txt", "alpha\n");
    let real = fixture.workspace().join("a.txt");
    let linked = fixture.workspace().join("linked.txt");
    std::os::unix::fs::symlink(&real, &linked).unwrap();
    let mut lapce = Lapce::start(fixture);
    open_confirmed(&mut lapce, "linked.txt");
    std::fs::write(&real, "beta\n").unwrap();
    wait_for_text(&mut lapce, std::slice::from_ref(&linked), "beta\n");
    open_confirmed(&mut lapce, "a.txt");
    let both = [linked, real.clone()];
    wait_for_text(&mut lapce, &both, "beta\n");
    std::fs::write(&real, "gamma\n").unwrap();
    wait_for_text(&mut lapce, &both, "gamma\n");
}

fn a_file_opened_from_the_explorer_shows_after_one_settle() {
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    lapce.settle();
    let label = "Label value=\"a.txt\"";
    assert_eq!(
        count_nodes(&lapce.snapshot(), label),
        1,
        "a.txt in the explorer only"
    );
    lapce.click_node(label);
    lapce.settle();
    let outline = lapce.snapshot();
    assert!(
        count_nodes(&outline, label) > 1,
        "a.txt in the explorer and on an editor tab; outline:\n{outline}"
    );

    assert_eq!(
        lapce.document_text("a.txt").as_deref(),
        Some("alpha\n"),
        "a.txt's document"
    );
}

/// Opens a.txt at `line` and runs `then` on its editor before the file's text is there.
fn before_the_text(
    lapce: &mut Lapce,
    line: Option<usize>,
    then: impl FnOnce(&lapce_app::editor::EditorData) + Send + 'static,
) {
    use lapce_app::editor::location::{EditorLocation, EditorPosition};
    lapce.settle();
    let path = lapce.fixture.workspace().join("a.txt");
    with_first_tab(lapce, move |tab| {
        use floem::reactive::SignalGet;
        let location = EditorLocation {
            path,
            position: line.map(EditorPosition::Line),
            scroll_offset: None,
            ignore_unconfirmed: false,
            same_editor_tab: false,
        };
        tab.main_split.jump_to_location(location, None);
        let editor = tab.main_split.active_editor.get_untracked().unwrap();
        assert!(!editor.doc().loaded(), "the text is not there yet");
        floem::reactive::Effect::batch(|| then(&editor));
    });
}

/// The file opens as if nothing had been done before its text was there, and takes edits then.
fn takes_no_edit_before_the_text(
    edit: impl FnOnce(&lapce_app::editor::EditorData) + Send + 'static,
) {
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\nbeta\n"));
    before_the_text(&mut lapce, Some(1), edit);
    assert_eq!(
        a_txt_carets(&lapce),
        [("alpha\nbeta\n".into(), vec![(6, 6)])]
    );
    lapce.type_text("x");
    lapce.settle();
    assert_eq!(active_editor_text(&lapce), "alpha\nxbeta\n");
    lapce.press_command_key("z", &[]);
    lapce.settle();
    assert_eq!(active_editor_text(&lapce), "alpha\nbeta\n", "one undo");
}

fn a_letter_typed_before_the_text_is_there_is_dropped() {
    use lapce_app::keypress::KeyPressFocus;
    takes_no_edit_before_the_text(|editor| {
        editor.receive_char("x");
        editor.receive_char("y");
    });
}

fn edit_commands_before_the_text_is_there_do_nothing() {
    use lapce_app::{
        command::{CommandKind, LapceCommand},
        keypress::KeyPressFocus,
    };
    use lapce_core::command::{EditCommand, MoveCommand};
    takes_no_edit_before_the_text(|editor| {
        for command in [
            CommandKind::Edit(EditCommand::InsertNewLine),
            CommandKind::Edit(EditCommand::InsertTab),
            CommandKind::Edit(EditCommand::DeleteBackward),
            CommandKind::Edit(EditCommand::Undo),
            CommandKind::Edit(EditCommand::Redo),
            CommandKind::Move(MoveCommand::Right),
            CommandKind::Move(MoveCommand::Down),
        ] {
            let command = LapceCommand {
                kind: command,
                data: None,
            };
            let modifiers = floem::ui_events::keyboard::Modifiers::empty();
            editor.run_command(&command, None, modifiers);
        }
    });
}

fn other_edits_before_the_text_is_there_do_nothing() {
    use floem::views::editor::text::Document;
    use lapce_core::{
        cursor::CursorAffinity, editor::EditType, selection::Selection,
    };
    takes_no_edit_before_the_text(|editor| {
        let start = || Selection::caret(0, CursorAffinity::Backward);
        let doc = editor.doc();
        doc.do_raw_edit(&[(start(), "raw")], EditType::Completion);
        doc.edit(&mut [(start(), "edit")].into_iter(), EditType::Completion);
        doc.reload("reload".into(), true);
    });
}

/// Vim's command for whole lines, which is its letter typed twice.
fn line_command(
    editor: &lapce_app::editor::EditorData,
    command: lapce_core::command::MotionModeCommand,
) {
    use lapce_app::{
        command::{CommandKind, LapceCommand},
        keypress::KeyPressFocus,
    };
    let command = LapceCommand {
        kind: CommandKind::MotionMode(command),
        data: None,
    };
    for _ in 0..2 {
        let modifiers = floem::ui_events::keyboard::Modifiers::empty();
        editor.run_command(&command, None, modifiers);
    }
}

fn vim(fixture: Fixture) -> Fixture {
    fixture.settings("[core]\nmodal = true\n")
}

fn vims_line_commands_before_the_text_is_there_do_nothing() {
    use lapce_core::command::MotionModeCommand::*;
    let fixture = Fixture::new().file("a.txt", "alpha\nbeta\n");
    let mut lapce = Lapce::start(vim(fixture));
    before_the_text(&mut lapce, Some(1), |editor| {
        let commands = [
            MotionModeIndent,
            MotionModeOutdent,
            MotionModeDelete,
            MotionModeYank,
        ];
        for command in commands {
            line_command(editor, command);
        }
    });
    assert_eq!(active_editor_text(&lapce), "alpha\nbeta\n");
    lapce.press_key("i", &[]);
    lapce.type_text("x");
    lapce.settle();
    assert_eq!(active_editor_text(&lapce), "alpha\nxbeta\n");
    lapce.press_command_key("s", &[]);
    lapce.settle();
    let saved = std::fs::read_to_string(lapce.fixture.workspace().join("a.txt"));
    assert_eq!(
        saved.unwrap(),
        "alpha\nxbeta\n",
        "the disk has what Lapce shows"
    );
}

fn vims_line_commands_leave_a_read_only_file_as_it_is() {
    use lapce_core::command::MotionModeCommand::*;
    let mut lapce = Lapce::start(vim(Fixture::new().file("a.txt", "")));
    lapce.settle();
    let path = lapce.fixture.workspace().join("a.txt");
    std::fs::write(&path, [0xff, 0xfe, 0xfd]).unwrap();
    before_the_text(&mut lapce, None, |_| {});
    let shown = active_editor_text(&lapce);
    assert!(!shown.is_empty(), "why the file cannot be read");
    with_first_tab(&mut lapce, |tab| {
        use floem::reactive::{SignalGet, SignalWith};
        let editor = tab.main_split.active_editor.get_untracked().unwrap();
        assert!(editor.doc().content.with_untracked(|c| c.read_only()));
        for command in [MotionModeIndent, MotionModeDelete] {
            line_command(&editor, command);
        }
    });
    assert_eq!(active_editor_text(&lapce), shown);
}

fn an_indent_in_vim_leaves_the_caret_on_its_letter() {
    let letters = "\u{4f60}\u{597d}\u{1f600}";
    let indented = format!("\t{letters}");
    let fixture = Fixture::new().file("a.txt", &indented);
    let fixture = fixture.file("b.txt", &indented);
    let mut lapce = Lapce::start(vim(fixture.file("c.txt", letters)));
    for (name, keys, after) in [
        ("a.txt", ["<", "<"], letters),
        ("b.txt", ["<", "h"], letters),
        ("c.txt", [">", ">"], &indented),
    ] {
        open_confirmed(&mut lapce, name);
        lapce.press_key("End", &[]);
        lapce.press_key("h", &[]);
        for key in keys {
            lapce.press_key(key, &[]);
        }
        lapce.settle();
        assert_eq!(active_editor_text(&lapce), after, "{keys:?}");
        lapce.press_key("i", &[]);
        lapce.type_text("x");
        lapce.press_key("Escape", &[]);
        lapce.settle();
        let typed = after.replace('\u{597d}', "x\u{597d}");
        assert_eq!(active_editor_text(&lapce), typed, "{keys:?}");
    }
}

fn an_edit_lapce_makes_itself_waits_for_the_text() {
    use lsp_types::{Position, Range, TextEdit};
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\nbeta\n"));
    before_the_text(&mut lapce, None, |editor| {
        let range = Range::new(Position::new(1, 0), Position::new(1, 4));
        editor.do_text_edit(&[TextEdit::new(range, "gamma".to_string())]);
    });
    assert_eq!(active_editor_text(&lapce), "alpha\ngamma\n");
}

fn a_settle_that_fails_names_what_is_pending_and_for_how_long() {
    use floem::prelude::SignalGet;

    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    lapce.settle();
    let (release, held) = std::sync::mpsc::channel::<()>();
    lapce.with_headless(move |lapce| {
        let window = lapce.app_data.windows.get_untracked();
        let tab = window.values().next().unwrap().window_tabs.get_untracked();
        tab[0].1.common.proxy.get_files(move |_| {
            let _ = held.recv();
        });
    });
    let bound = std::time::Duration::from_millis(2200);
    let pending = lapce.settle_within(bound).unwrap_err();
    assert!(pending.contains(", GetFiles\""), "{pending}");
    let (_, age) = pending.rsplit_once(", for ").unwrap();
    let age: f64 = age.split_once('s').unwrap().0.parse().unwrap();
    assert!((1.0..60.0).contains(&age), "{pending}");
    release.send(()).unwrap();
    lapce.settle();
}

/// The time is over only where work is still pending.
fn a_settle_without_a_window_names_no_time() {
    let fixture = Fixture::new()
        .keymaps("[[keymaps]]\ncommand = \"close_window\"\nkey = \"Ctrl+Alt+F4\"\n");
    let mut lapce = Lapce::start(fixture);
    lapce.settle();
    lapce.press_key_closing_window("F4", &["ctrl", "alt"]);
    let settle = std::panic::AssertUnwindSafe(|| lapce.settle());
    let told = std::panic::catch_unwind(settle).unwrap_err();
    let told = told.downcast_ref::<String>().unwrap();
    assert!(
        told.starts_with("Lapce did not settle: no window"),
        "{told}"
    );
}

fn a_proxy_request_is_pending_until_its_response_handler_has_run() {
    use floem::prelude::SignalGet;

    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    lapce.settle();
    let (release, held) = std::sync::mpsc::channel::<()>();
    let (ran, handler_ran) = std::sync::mpsc::channel::<()>();
    let while_held = lapce.with_headless(move |lapce| {
        let window = lapce.app_data.windows.get_untracked();
        let tab = window.values().next().unwrap().window_tabs.get_untracked();
        tab[0].1.common.proxy.get_files(move |_| {
            let _ = held.recv();
            let _ = ran.send(());
        });
        lapce
            .app
            .settle_within(std::time::Duration::ZERO)
            .map_err(|err| err.to_string())
    });
    let pending = while_held.expect_err("settled while a response handler was held");
    assert!(
        pending.contains("proxy request"),
        "a proxy request among the pending work:\n{pending}"
    );
    release.send(()).unwrap();
    lapce.settle();
    handler_ran
        .try_recv()
        .expect("the response handler ran before the settle returned");
}

/// How long a test watches for something that should not happen.
const QUIET: std::time::Duration = std::time::Duration::from_secs(5);

fn with_the_flags_lapce_makes_no_connection_to_the_proxy() {
    let proxy = CountingListener::start();
    let mut lapce = Lapce::start(
        Fixture::new()
            .file("a.txt", "alpha\n")
            .env("https_proxy", proxy.url())
            .env("HTTPS_PROXY", proxy.url()),
    );
    lapce.settle();
    lapce.never(QUIET, "Lapce connected to the proxy", || {
        proxy.connections() > 0
    });
}

fn without_the_flags_lapce_reaches_the_proxy() {
    let proxy = CountingListener::start();
    let mut lapce = Lapce::start(
        Fixture::new()
            .without_flags()
            .file("a.txt", "alpha\n")
            .env("https_proxy", proxy.url())
            .env("HTTPS_PROXY", proxy.url()),
    );
    lapce.wait_until("a connection to the proxy", || proxy.connections() > 0);
}

/// Opens `name` from the explorer and confirms its tab, so another file opens beside it.
pub fn open_confirmed(lapce: &mut Lapce, name: &str) {
    lapce.settle();
    lapce.click_node(&format!("Label value=\"{name}\""));
    lapce.settle();
    lapce.focus_editor();
    lapce.go_to_location();
}

/// Closes the focused editor tab child, as the user's Cmd/Ctrl+W does.
pub fn close_focused_editor(lapce: &mut Lapce) {
    lapce.focus_editor();
    lapce.press_command_key("w", &[]);
    lapce.settle();
}

fn close_a_confirmed_editor_tab(lapce: &mut Lapce) {
    open_confirmed(lapce, "a.txt");
    close_focused_editor(lapce);
}

fn split_a_file(lapce: &mut Lapce) {
    open_confirmed(lapce, "a.txt");
    lapce.run_command("Split Vertical");
}

pub fn open_an_untitled_file(lapce: &mut Lapce) {
    lapce.settle();
    lapce.run_command("New File");
}

pub fn open_a_diff_editor(lapce: &mut Lapce) {
    lapce.wait_for("the explorer lists changed.txt", |o| {
        has_node(o, "Label value=\"changed.txt\"")
    });
    lapce.open_source_control();
    lapce.wait_for("Source Control lists changed.txt", |o| {
        has_node(o, "Label value=\"changed.txt\"")
    });
    lapce.click_node("Label value=\"changed.txt\"");
    lapce.settle();
}

fn a_click_on_a_tab_beside_the_split_icons_shows_it() {
    use floem::reactive::{SignalGet, SignalUpdate};
    let names: Vec<String> = (0..10).map(|n| format!("file{n}.txt")).collect();
    let files = names.iter().fold(Fixture::new(), |f, n| f.file(n, "a\n"));
    let mut lapce = Lapce::start(files);
    for name in &names {
        open_confirmed(&mut lapce, name);
    }
    lapce.settle();
    let active = |lapce: &Lapce| {
        read_first_tab(lapce, |tab| {
            let id = tab.main_split.active_editor_tab.get_untracked().unwrap();
            let tabs = tab.main_split.editor_tabs.get_untracked();
            tabs[&id].get_untracked().active
        })
    };
    with_first_tab(&mut lapce, |tab| {
        let id = tab.main_split.active_editor_tab.get_untracked().unwrap();
        let tabs = tab.main_split.editor_tabs.get_untracked();
        tabs[&id].update(|tab| tab.active = 0);
    });
    lapce.settle();
    assert_eq!(active(&lapce), 0);
    let outline = lapce.snapshot();
    let left_of = |node: &str| find_node(&outline, node).and_then(bounds).unwrap().0;
    let x = left_of("Button \"Split Horizontally\"") - 15.0;
    assert!(left_of("Tab \"file3.txt\"") < x, "a tab is there");
    lapce.click_at(x, 50.0);
    lapce.settle();
    assert_eq!(active(&lapce), 3);
}

fn closing_a_confirmed_editor_tab_raises_no_diagnostic() {
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    lapce.settle();
    let closed = count_nodes(&lapce.snapshot(), "Label value=\"a.txt\"");
    close_a_confirmed_editor_tab(&mut lapce);
    assert_eq!(
        count_nodes(&lapce.snapshot(), "Label value=\"a.txt\""),
        closed,
        "a.txt's labels after the close, as before it opened"
    );
}

fn open_editors_follows_after_a_nested_split_has_closed() {
    let mut lapce = Lapce::start(two_files());
    split_a_file(&mut lapce);
    lapce.run_command("Split Horizontal");
    let group = |n: u32| format!("Label value=\"Group {n}\"");
    lapce.wait_for("three groups", |o| has_node(o, &group(3)));
    close_focused_editor(&mut lapce);
    close_focused_editor(&mut lapce);
    let outline = lapce.snapshot();
    assert!(
        has_node(&outline, &group(1)) && !has_node(&outline, &group(2)),
        "one group is left; outline:\n{outline}"
    );
    let rows =
        |lapce: &mut Lapce| count_nodes(&lapce.snapshot(), "Label value=\"b.txt\"");
    let before = rows(&mut lapce);
    open_confirmed(&mut lapce, "b.txt");
    lapce.settle();
    // Its tab and its row in Open Editors.
    assert!(rows(&mut lapce) >= before + 2, "Open Editors lists b.txt");
}

fn closing_one_of_two_splits_of_a_file_raises_no_diagnostic() {
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    let label = "Label value=\"a.txt\"";
    open_confirmed(&mut lapce, "a.txt");
    let one = count_nodes(&lapce.snapshot(), label);
    lapce.run_command("Split Vertical");
    let two = count_nodes(&lapce.snapshot(), label);
    assert!(
        two > one,
        "a.txt's labels: {one} with one editor, {two} after the split"
    );
    close_focused_editor(&mut lapce);
    assert_eq!(
        count_nodes(&lapce.snapshot(), label),
        one,
        "a.txt's labels after closing one split, as with one editor"
    );
}

fn closing_an_untitled_file_raises_no_diagnostic() {
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    open_an_untitled_file(&mut lapce);
    assert!(
        has_node(&lapce.snapshot(), "Label value=\"Untitled-1\""),
        "an Untitled-1 tab"
    );
    close_focused_editor(&mut lapce);
    let outline = lapce.snapshot();
    assert!(
        !has_node(&outline, "Label value=\"Untitled-1\""),
        "no Untitled-1 tab after the close; outline:\n{outline}"
    );
}

fn closing_a_diff_editor_tab_raises_no_diagnostic() {
    let mut lapce = Lapce::start(repository(true));
    let label = "Label value=\"changed.txt\"";
    open_a_diff_editor(&mut lapce);
    let open = count_nodes(&lapce.snapshot(), label);
    close_focused_editor(&mut lapce);
    let outline = lapce.snapshot();
    assert!(
        count_nodes(&outline, label) < open,
        "changed.txt's labels: {open} with the diff open, fewer after it closes; outline:\n{outline}"
    );
}

fn splitting_a_confirmed_tab_gives_a_confirmed_tab() {
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    split_a_file(&mut lapce);
    let confirmed = lapce.with_headless(|lapce| {
        use floem::reactive::SignalGet;
        let tab = first_tab(lapce);
        let editor_tabs = tab.main_split.editor_tabs.get_untracked();
        let mut confirmed = Vec::new();
        for editor_tab in editor_tabs.values() {
            for (_, _, child) in editor_tab.get_untracked().children {
                if let lapce_app::editor_tab::EditorTabChild::Editor(id) = child {
                    let editor =
                        tab.main_split.editors.editor_untracked(id).unwrap();
                    confirmed.push(editor.confirmed.get_untracked());
                }
            }
        }
        confirmed
    });
    assert_eq!(confirmed, [true, true], "each split's tab is confirmed");
}

fn opening_a_file_over_a_preview_tab_raises_no_diagnostic() {
    let mut lapce = Lapce::start(
        Fixture::new()
            .file("a.txt", "alpha\n")
            .file("b.txt", "beta\n"),
    );
    lapce.settle();
    let (a, b) = ("Label value=\"a.txt\"", "Label value=\"b.txt\"");
    let closed = count_nodes(&lapce.snapshot(), a);
    lapce.click_node(a);
    lapce.settle();
    let open = count_nodes(&lapce.snapshot(), a);
    lapce.click_node(b);
    lapce.settle();
    let outline = lapce.snapshot();
    assert_eq!(
        (count_nodes(&outline, a), count_nodes(&outline, b)),
        (closed, open),
        "a.txt's and b.txt's labels: b.txt took a.txt's preview tab; outline:\n{outline}"
    );
}

/// Keyboard Shortcuts takes the preview tab of a file listed under Open Editors.
fn keyboard_shortcuts_taking_a_listed_preview_tab_raises_no_diagnostic() {
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    lapce.settle();
    lapce.click_node("Label value=\"a.txt\"");
    lapce.settle();
    lapce.run_command("Open Keyboard Shortcuts");
    lapce.wait_for("Keyboard Shortcuts opens in the preview tab", |o| {
        has_node(o, "Label value=\"Keyboard Shortcuts\"")
    });
}

fn closing_an_edited_file_after_it_replaced_a_diff_preview_asks_to_save() {
    let mut lapce = Lapce::start(repository(true));
    open_a_diff_editor(&mut lapce);
    lapce.open_file_explorer();
    open_confirmed(&mut lapce, "kept.txt");
    lapce.type_keys("x");
    lapce.settle();
    close_focused_editor(&mut lapce);
    lapce.wait_for("the save prompt for kept.txt", |o| {
        o.contains("Do you want to save the changes you made to kept.txt?")
    });
}

/// Opens a.txt and b.txt side by side in a vertical split.
fn open_two_files_in_a_split(lapce: &mut Lapce) {
    open_confirmed(lapce, "a.txt");
    lapce.run_command("Split Vertical");
    lapce.click_node("Label value=\"b.txt\"");
    lapce.settle();
    lapce.go_to_location();
}

/// A workspace with editors in a split, the terminal open, and the palette used.
fn a_busy_window_tab(lapce: &mut Lapce) {
    open_two_files_in_a_split(lapce);
    lapce.focus_terminal();
    lapce.settle();
}

pub fn two_files() -> Fixture {
    Fixture::new()
        .file("a.txt", "alpha\n")
        .file("b.txt", "beta\n")
}

/// Runs New File from the palette and waits for its tab.
fn palette_still_works(lapce: &mut Lapce) {
    lapce.run_command("New File");
    lapce.wait_for("New File from the palette opens Untitled-1", |o| {
        has_node(o, "Label value=\"Untitled-1\"")
    });
}

#[cfg(feature = "automation")]
fn quitting_with_no_editor_open_exits_cleanly() {
    let mut lapce = Lapce::start(two_files());
    lapce.settle();
    lapce.quit();
}

#[cfg(feature = "automation")]
fn quitting_with_two_files_in_a_vertical_split_exits_cleanly() {
    let mut lapce = Lapce::start(two_files());
    open_two_files_in_a_split(&mut lapce);
    lapce.quit();
}

#[cfg(feature = "automation")]
fn quitting_and_starting_again_restores_two_files_in_a_split() {
    let fixture = two_files();
    let mut lapce = Lapce::start(fixture.clone());
    open_two_files_in_a_split(&mut lapce);
    let labels = |o: &str| {
        (
            count_nodes(o, "Label value=\"a.txt\""),
            count_nodes(o, "Label value=\"b.txt\""),
        )
    };
    let before = labels(&lapce.snapshot());
    lapce.quit();
    drop(lapce);
    let mut lapce = Lapce::start(fixture);
    lapce.wait_for("a.txt and b.txt open again in their split", |o| {
        labels(o) == before
    });
}

fn closing_a_window_tab_raises_no_diagnostic_and_leaves_the_other_working() {
    let mut lapce = Lapce::start(two_files());
    a_busy_window_tab(&mut lapce);
    lapce.run_command("Create New Window Tab");
    lapce.run_command("Go To Previous Window Tab");
    lapce.run_command("Close Current Window Tab");
    palette_still_works(&mut lapce);
}

fn reloading_the_window_raises_no_diagnostic() {
    let mut lapce = Lapce::start(two_files());
    a_busy_window_tab(&mut lapce);
    lapce.run_command("Reload Window");
    lapce.wait_for("the explorer lists a.txt again", |o| {
        has_node(o, "Label value=\"a.txt\"")
    });
    palette_still_works(&mut lapce);
}

fn opening_another_folder_in_the_window_tab_raises_no_diagnostic() {
    let fixture = two_files().file("other/c.txt", "gamma\n");
    let other = fixture.workspace().join("other");
    let mut lapce = Lapce::start(fixture);
    a_busy_window_tab(&mut lapce);
    lapce.with_headless(move |lapce| {
        use floem::reactive::SignalGet;
        let windows = lapce.app_data.windows.get_untracked();
        let window = windows.values().next().unwrap();
        window.run_window_command(lapce_app::command::WindowCommand::SetWorkspace {
            workspace: lapce_app::workspace::LapceWorkspace {
                kind: lapce_app::workspace::LapceWorkspaceType::Local,
                path: Some(other),
                last_open: 0,
            },
        });
    });
    lapce.wait_for("the explorer lists c.txt", |o| {
        has_node(o, "Label value=\"c.txt\"")
    });
    palette_still_works(&mut lapce);
}

#[cfg(feature = "automation")]
fn closing_one_of_two_windows_raises_no_diagnostic_and_leaves_the_other_working() {
    // The palette ranks Close Current Window Tab first for any query that matches Close Window.
    let fixture = two_files()
        .keymaps("[[keymaps]]\ncommand = \"close_window\"\nkey = \"Ctrl+Alt+F4\"\n");
    let mut lapce = Lapce::start(fixture);
    open_confirmed(&mut lapce, "a.txt");
    let first = lapce.windows();
    lapce.run_command("New Window");
    let both = lapce.wait_for_windows(2);
    let new = both.iter().copied().find(|w| !first.contains(w)).unwrap();
    lapce.switch_to_window(new);
    lapce.press_key_closing_window("F4", &["ctrl", "alt"]);
    assert_eq!(lapce.wait_for_windows(1), first, "the first window is left");
    lapce.switch_to_window(first[0]);
    palette_still_works(&mut lapce);
}

fn a_closed_window_tab_ends_its_main_split_and_panels() {
    let mut lapce = Lapce::start(two_files());
    a_busy_window_tab(&mut lapce);
    lapce.with_headless(|lapce| {
        let tab = first_tab(lapce);
        hold("the main split's splits", tab.main_split.splits);
        hold("the main split's editor tabs", tab.main_split.editor_tabs);
        hold("the panels' order", tab.panel.panels);
        hold("the panels' sizes", tab.panel.size);
        hold("the terminal's tabs", tab.terminal.tab_info);
        hold("the palette's items", tab.palette.items);
    });
    lapce.run_command("Create New Window Tab");
    lapce.run_command("Go To Previous Window Tab");
    lapce.run_command("Close Current Window Tab");
    assert_eq!(
        still_alive(&lapce),
        Vec::<&str>::new(),
        "state alive after the close"
    );
}

/// A handle's name, and whether the state it reads still lives.
type Held = (&'static str, Box<dyn Fn() -> bool>);

thread_local! {
    /// Handles to state Lapce should end, kept on Lapce's thread.
    static HELD: std::cell::RefCell<Vec<Held>> = Default::default();
}

/// Keeps a handle to `signal` under `name`, to check later whether it was disposed. Runs on
/// Lapce's thread.
pub fn hold<T: 'static>(name: &'static str, signal: floem::reactive::RwSignal<T>) {
    use floem::reactive::SignalWith;
    HELD.with_borrow_mut(|held| {
        held.push((
            name,
            Box::new(move || signal.try_with_untracked(|v| v.is_some())),
        ))
    });
}

/// The held handles whose state still lives.
pub fn still_alive(lapce: &Lapce) -> Vec<&'static str> {
    lapce.with_headless(|_| {
        HELD.with_borrow(|held| {
            held.iter()
                .filter(|(_, alive)| alive())
                .map(|(name, _)| *name)
                .collect()
        })
    })
}

/// The first window tab.
fn first_tab(
    lapce: &lapce_app::test_support::HeadlessLapce,
) -> std::rc::Rc<lapce_app::window_tab::WindowTabData> {
    use floem::reactive::SignalGet;
    let windows = lapce.app_data.windows.get_untracked();
    let tabs = windows.values().next().unwrap().window_tabs.get_untracked();
    tabs.iter().next().unwrap().1.clone()
}

/// Holds the active editor's signals, its floem editor's, and its editor tab's.
fn hold_active_editor(lapce: &Lapce) {
    lapce.with_headless(|lapce| {
        use floem::reactive::SignalGet;
        let tab = first_tab(lapce);
        let editor = tab
            .main_split
            .active_editor
            .get_untracked()
            .expect("an active editor");
        hold("the editor's kind", editor.kind);
        hold("the editor's confirmed", editor.confirmed);
        hold("the floem editor's cursor", editor.editor.cursor);
        if let Some(id) = editor.editor_tab_id.get_untracked() {
            let editor_tab = tab.main_split.editor_tabs.get_untracked()[&id];
            hold("the editor tab", editor_tab);
            hold(
                "the editor tab's locations",
                editor_tab.get_untracked().locations,
            );
        }
    });
}

/// The address of `name`'s document in the main split's documents, if it is there.
fn file_document(lapce: &Lapce, name: &str) -> Option<usize> {
    let path = lapce.fixture.workspace().join(name);
    lapce.with_headless(move |lapce| {
        use floem::reactive::SignalGet;
        first_tab(lapce)
            .main_split
            .docs
            .get_untracked()
            .iter()
            .find(|(p, _)| p.ends_with(path.file_name().unwrap()))
            .map(|(_, doc)| std::rc::Rc::as_ptr(doc) as usize)
    })
}

fn a_closed_editor_and_its_editor_tab_end_and_the_file_document_stays() {
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    open_confirmed(&mut lapce, "a.txt");
    hold_active_editor(&lapce);
    let document =
        file_document(&lapce, "a.txt").expect("a.txt's document while open");
    close_focused_editor(&mut lapce);
    assert_eq!(
        still_alive(&lapce),
        Vec::<&str>::new(),
        "state alive after the close"
    );
    assert_eq!(
        file_document(&lapce, "a.txt"),
        Some(document),
        "a.txt's document after its last editor closed"
    );
    open_confirmed(&mut lapce, "a.txt");
    assert_eq!(
        file_document(&lapce, "a.txt"),
        Some(document),
        "a.txt's document after reopening it"
    );
}

fn a_closed_restored_editor_ends() {
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    open_confirmed(&mut lapce, "a.txt");
    let open = count_nodes(&lapce.snapshot(), "Label value=\"a.txt\"");
    lapce.run_command("Reload Window");
    lapce.wait_for("the reloaded window tab shows a.txt's editor", |o| {
        count_nodes(o, "Label value=\"a.txt\"") == open
    });
    hold_active_editor(&lapce);
    close_focused_editor(&mut lapce);
    assert_eq!(
        still_alive(&lapce),
        Vec::<&str>::new(),
        "state alive after the close"
    );
}

fn a_closed_split_editor_ends() {
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    split_a_file(&mut lapce);
    lapce.focus_editor();
    hold_active_editor(&lapce);
    close_focused_editor(&mut lapce);
    assert_eq!(
        still_alive(&lapce),
        Vec::<&str>::new(),
        "state alive after the close"
    );
}

fn a_closed_untitled_file_and_its_document_end() {
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    open_an_untitled_file(&mut lapce);
    hold_active_editor(&lapce);
    lapce.with_headless(|lapce| {
        use floem::reactive::SignalGet;
        let editor = first_tab(lapce)
            .main_split
            .active_editor
            .get_untracked()
            .unwrap();
        hold("the untitled document's buffer", editor.doc().buffer);
    });
    close_focused_editor(&mut lapce);
    assert_eq!(
        still_alive(&lapce),
        Vec::<&str>::new(),
        "state alive after the close"
    );
}

fn a_closed_diff_editor_ends() {
    let mut lapce = Lapce::start(repository(true));
    open_a_diff_editor(&mut lapce);
    lapce.with_headless(|lapce| {
        use floem::reactive::SignalGet;
        let tab = first_tab(lapce);
        let diff_editors = tab.main_split.diff_editors.get_untracked();
        let (_, diff) = diff_editors.iter().next().expect("a diff editor");
        hold("the diff editor's focus", diff.focus_right);
        hold("the diff editor's confirmed", diff.confirmed);
        hold("the left editor's kind", diff.left.kind);
        hold("the left floem editor's cursor", diff.left.editor.cursor);
        hold("the right editor's kind", diff.right.kind);
        hold("the right floem editor's cursor", diff.right.editor.cursor);
    });
    close_focused_editor(&mut lapce);
    assert_eq!(
        still_alive(&lapce),
        Vec::<&str>::new(),
        "state alive after the close"
    );
}

/// A fixture whose Lapce raises one floem diagnostic as it starts.
fn raising_a_diagnostic() -> Fixture {
    Fixture::new()
        .file("a.txt", "alpha\n")
        .env(lapce_app::test_support::RAISE_DIAGNOSTIC_VAR, "1")
}

fn inner_a_raised_diagnostic_not_expected() {
    let mut lapce = Lapce::start(raising_a_diagnostic());
    lapce.settle();
}

fn a_raised_diagnostic_expected_passes() {
    let mut lapce = Lapce::start(raising_a_diagnostic());
    lapce.expect_diagnostic(floem::diagnostics::DiagnosticKind::DisposedReader);
    lapce.settle();
}

fn a_diagnostic_lapce_raises_fails_the_test_unless_expected() {
    let outcome = crate::run_in_child("inner_a_raised_diagnostic_not_expected");
    let output = outcome.expect_err("the test passed with an unexpected diagnostic");
    assert!(
        output.contains("unexpected diagnostic: an effect stops updating because a signal it read was disposed"),
        "the failure does not name the diagnostic:\n{output}"
    );
}

/// Where the inner test writes the pids of the processes it started.
#[cfg(unix)]
const PIDS_FILE: &str = "LAPCE_TEST_PIDS_FILE";

#[cfg(unix)]
fn inner_holding_pending_work_forever() {
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    let me = std::process::id();
    lapce.wait_until("the terminal's shell starts", || {
        !crate::descendants(me).is_empty()
    });
    // A command that outlives the shell's hangup, as a test's terminal command may.
    lapce.focus_terminal();
    lapce.type_keys("nohup sleep 600 >/dev/null 2>&1 &");
    lapce.press_key("Enter", &[]);
    lapce.wait_until("the command starts", || crate::descendants(me).len() > 1);
    let pids: Vec<String> = crate::descendants(me)
        .into_iter()
        .map(|pid| pid.to_string())
        .collect();
    std::fs::write(std::env::var(PIDS_FILE).unwrap(), pids.join("\n")).unwrap();
    lapce.with_app(|_| {
        std::mem::forget(
            floem::settle::PendingWork::current().guard("held forever by the test"),
        )
    });
    lapce.settle();
}

#[cfg(unix)]
fn a_test_that_never_settles_fails_at_its_bound_and_leaves_no_process() {
    let pids = tempfile::NamedTempFile::new().unwrap();
    let started = std::time::Instant::now();
    let outcome = crate::run_in_child_with(
        "inner_holding_pending_work_forever",
        &[
            ("LAPCE_TEST_BOUND_SECS", "10"),
            (PIDS_FILE, pids.path().to_str().unwrap()),
        ],
    );
    let output = outcome.expect_err("a test that never settles passed");
    assert!(
        output.contains("held forever by the test"),
        "the failure does not name the guard:\n{output}"
    );
    assert!(
        started.elapsed() < std::time::Duration::from_secs(60),
        "the test ran past its bound: {:?}",
        started.elapsed()
    );
    let pids: Vec<u32> = std::fs::read_to_string(pids.path())
        .unwrap()
        .lines()
        .filter_map(|pid| pid.parse().ok())
        .collect();
    assert!(!pids.is_empty(), "the test started no process to check");
    let alive = |pid: &u32| {
        // SAFETY: signal 0 only checks that the process exists.
        unsafe { libc::kill(*pid as libc::pid_t, 0) == 0 }
    };
    let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while pids.iter().any(alive) && std::time::Instant::now() < until {
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    let left: Vec<&u32> = pids.iter().filter(|pid| alive(pid)).collect();
    assert!(
        left.is_empty(),
        "processes left behind: {left:?} of {pids:?}"
    );
}

/// A plugin that activates in any workspace with a .txt file, whose wasm cannot load, so its
/// activation logs an error.
const ACTIVATING_PLUGIN: &[(&str, &[u8])] = &[
    (
        "volt.toml",
        b"name = \"activates-on-txt\"\nversion = \"0.1.0\"\ndisplay-name = \"Activates on txt\"\nauthor = \"test\"\ndescription = \"test\"\nwasm = \"lapce.wasm\"\n[activation]\nworkspace-contains = [\"**/*.txt\"]\n",
    ),
    ("lapce.wasm", b"not wasm"),
];

/// Whether `log` has the line Lapce logs when it starts the plugin's wasm, which fails to load.
/// The line names the wasm's path, in the platform's separators.
fn activated(log: &str) -> bool {
    let wasm = std::path::Path::new("test.activates-on-txt").join("lapce.wasm");
    log.contains(&format!("{}:1:1", wasm.display()))
}

fn with_plugins_disabled_a_matching_plugin_is_not_activated() {
    let mut lapce = Lapce::start(
        Fixture::new()
            .file("a.txt", "alpha\n")
            .plugin("test.activates-on-txt", ACTIVATING_PLUGIN),
    );
    lapce.settle();
    let profile = lapce.fixture.profile().to_path_buf();
    lapce.never(QUIET, "the plugin was loaded", move || {
        logged(&profile).contains("activates-on-txt")
    });
}

fn without_the_flags_a_matching_plugin_is_activated() {
    let mut lapce = Lapce::start(
        Fixture::new()
            .without_flags()
            .file("a.txt", "alpha\n")
            .plugin("test.activates-on-txt", ACTIVATING_PLUGIN),
    );
    let profile = lapce.fixture.profile().to_path_buf();
    lapce.wait_until("the plugin's activation", move || {
        activated(&logged(&profile))
    });
}

fn a_plugins_calls_are_not_in_the_log() {
    let script = crate::language_server::Script::new();
    let mut lapce = Lapce::start(two_files().language_server(script));
    let profile = lapce.fixture.profile().to_path_buf();
    let received = profile.join("scripted-language-server/received.jsonl");
    lapce.wait_until("the plugin's server is started", || received.exists());
    lapce.never(QUIET, "a call was logged", move || {
        logged(&profile).contains("wasmtime")
    });
}

fn inner_modal_on() {
    let mut lapce = Lapce::start(
        Fixture::new()
            .file("a.txt", "alpha\n")
            .settings("[core]\nmodal = true\n"),
    );
    lapce.settle();
    lapce.wait_for("modal editing from this profile", |o| {
        has_node(o, "Label value=\"Normal\"")
    });
}

fn inner_modal_off() {
    let mut lapce = Lapce::start(
        Fixture::new()
            .file("a.txt", "alpha\n")
            .settings("[core]\nmodal = false\n"),
    );
    lapce.settle();
    let outline = lapce.snapshot();
    assert!(
        !has_node(&outline, "Label value=\"Normal\""),
        "modal editing in a profile without it; outline:\n{outline}"
    );
}

fn two_tests_in_parallel_each_see_their_own_settings() {
    let on = std::thread::spawn(|| crate::run_in_child("inner_modal_on"));
    let off = std::thread::spawn(|| crate::run_in_child("inner_modal_off"));
    let (on, off) = (on.join().unwrap(), off.join().unwrap());
    assert!(
        on.is_ok() && off.is_ok(),
        "modal on: {on:?}\nmodal off: {off:?}"
    );
}

fn inner_opens_a_file() {
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    lapce.settle();
    lapce.click_node("Label value=\"a.txt\"");
    lapce.settle();
    let outline = lapce.snapshot();
    assert!(
        count_nodes(&outline, "Label value=\"a.txt\"") > 1,
        "a.txt did not open; outline:\n{outline}"
    );
}

fn inner_fails_with_a_file_open() {
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    editor_on_a_txt(&mut lapce);
    panic!("the test fails with a file open");
}

fn a_test_leaves_no_folder_behind_whether_it_passes_or_fails() {
    for (inner, passes) in [
        ("inner_opens_a_file", true),
        ("inner_fails_with_a_file_open", false),
    ] {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().to_str().unwrap();
        let outcome = crate::run_in_child_with(
            inner,
            &[("TMPDIR", path), ("TMP", path), ("TEMP", path)],
        );
        assert_eq!(outcome.is_ok(), passes, "{inner}: {outcome:?}");
        let left: Vec<_> = std::fs::read_dir(temp.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert!(left.is_empty(), "{inner} left {left:?} in the temp folder");
    }
}

/// What the profile's database holds of the window open when Lapce stopped, or `None`.
fn saved_window(fixture: &Fixture) -> Option<String> {
    std::fs::read_to_string(fixture.profile().join("config/db/app")).ok()
}

fn stopping_lapce_saves_its_open_window() {
    let fixture = Fixture::new().file("a.txt", "alpha\n");
    let mut lapce = Lapce::start(fixture.clone());
    lapce.settle();
    assert_eq!(saved_window(&fixture), None, "while the window is open");
    drop(lapce);
    let saved = saved_window(&fixture).expect("the database holds the window");
    let folder = fixture.workspace().file_name().unwrap().to_str().unwrap();
    assert!(
        saved.contains(folder),
        "the saved window has the workspace {folder}: {saved}"
    );
}

fn stopping_lapce_waits_for_the_saves_already_queued() {
    use lapce_app::{db::LapceDb, workspace::LapceWorkspace};

    // Enough that writing them takes longer than closing the window.
    const SAVES: usize = 20_000;

    let fixture = Fixture::new();
    let mut lapce = Lapce::start(fixture.clone());
    lapce.settle();
    let db = LapceDb::global();
    let workspace = LapceWorkspace::default();
    let path = std::path::Path::new("a.txt");
    for offset in 1..=SAVES {
        db.save_doc_position(
            &workspace,
            path.to_path_buf(),
            offset,
            floem::kurbo::Vec2::ZERO,
            None,
        );
    }
    drop(lapce);
    let saved = db.get_doc_info(&workspace, path).expect("a.txt is saved");
    assert_eq!(
        saved.cursor_offset, SAVES,
        "the last queued save is written"
    );
}

/// Runs `inner_opens_a_file` with `HOME` and the XDG folders at `home`.
fn opens_a_file_with_home_at(home: &std::path::Path) -> Result<String, String> {
    let path = home.to_str().unwrap();
    crate::run_in_child_with(
        "inner_opens_a_file",
        &[
            ("HOME", path),
            ("XDG_CONFIG_HOME", path),
            ("XDG_DATA_HOME", path),
            ("XDG_CACHE_HOME", path),
        ],
    )
}

#[cfg(unix)]
fn a_test_passes_with_home_empty_and_unwritable() {
    use std::os::unix::fs::PermissionsExt;
    let home = tempfile::tempdir().unwrap();
    std::fs::set_permissions(home.path(), std::fs::Permissions::from_mode(0o555))
        .unwrap();
    let outcome = opens_a_file_with_home_at(home.path());
    std::fs::set_permissions(home.path(), std::fs::Permissions::from_mode(0o755))
        .unwrap();
    assert!(
        outcome.is_ok(),
        "the test failed with HOME unwritable: {outcome:?}"
    );
}

fn a_test_writes_nothing_to_home() {
    let home = tempfile::tempdir().unwrap();
    let outcome = opens_a_file_with_home_at(home.path());
    assert!(outcome.is_ok(), "the test failed: {outcome:?}");
    // Mesa, the GL driver, keeps its shader cache in XDG_CACHE_HOME; Lapce writes nothing there.
    let written: Vec<_> = walkdir(home.path())
        .into_iter()
        .filter(|path| {
            !path.strip_prefix(home.path()).is_ok_and(|p| {
                p.starts_with("mesa_shader_cache_db")
                    || p.starts_with("mesa_shader_cache")
            })
        })
        .collect();
    assert!(written.is_empty(), "written under HOME: {written:?}");
}

fn walkdir(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(dir).unwrap().flatten() {
        let path = entry.path();
        if path.is_dir() {
            found.extend(walkdir(&path));
        }
        found.push(path);
    }
    found
}

fn a_git_fixture_shows_its_branch_and_that_it_has_changes() {
    let mut lapce = Lapce::start(
        Fixture::new()
            .file("a.txt", "alpha\n")
            .git("fixture-branch", &[("a.txt", "changed\n")]),
    );
    lapce.settle();
    lapce.wait_for("the fixture's branch with changes in the status bar", |o| {
        has_node(o, "Label value=\"fixture-branch*\"")
    });
}

fn a_workspace_without_git_shows_no_branch() {
    let branch = std::process::Command::new("git")
        .args(["rev-parse", "--abbrev-ref", "HEAD"])
        .start_for_output()
        .map(|out| String::from_utf8_lossy(&out.stdout).trim().to_string())
        .unwrap_or_default();
    assert!(
        !branch.is_empty(),
        "the tests run inside the Lapce checkout's git repository"
    );
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    lapce.settle();
    let until = std::time::Instant::now() + QUIET;
    while std::time::Instant::now() < until {
        lapce.settle();
        let outline = lapce.snapshot();
        assert!(
            !has_node(&outline, &format!("Label value=\"{branch}\""))
                && !has_node(&outline, &format!("Label value=\"{branch}*\"")),
            "the checkout's branch {branch} shows for a workspace without git; outline:\n{outline}"
        );
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}

/// A git repository on branch `main` with `kept.txt` and `changed.txt` committed, and, if
/// `change`, `changed.txt` edited since.
pub fn repository(change: bool) -> Fixture {
    let edits: &[(&str, &str)] = if change {
        &[("changed.txt", "after\n")]
    } else {
        &[]
    };
    Fixture::new()
        .file("kept.txt", "kept\n")
        .file("changed.txt", "before\n")
        .git("main", edits)
}

fn the_explorer_status_bar_and_source_control_show_an_uncommitted_change() {
    let mut lapce = Lapce::start(repository(true));
    lapce.wait_for("the explorer lists both files", |o| {
        has_node(o, "Label value=\"changed.txt\"")
            && has_node(o, "Label value=\"kept.txt\"")
    });
    lapce.wait_for("the status bar shows main with the change mark", |o| {
        has_node(o, "Label value=\"main*\"")
    });
    lapce.open_source_control();
    lapce.wait_for("Source Control lists changed.txt alone", |o| {
        has_node(o, "Label value=\"changed.txt\"")
            && !has_node(o, "Label value=\"kept.txt\"")
    });
}

fn a_clean_repository_shows_no_change_mark_and_no_changed_file() {
    let mut lapce = Lapce::start(repository(false));
    lapce.wait_for("the explorer lists both files", |o| {
        has_node(o, "Label value=\"changed.txt\"")
            && has_node(o, "Label value=\"kept.txt\"")
    });
    lapce.wait_for("the status bar shows main", |o| {
        has_node(o, "Label value=\"main\"")
    });
    lapce.open_source_control();
    let until = std::time::Instant::now() + QUIET;
    while std::time::Instant::now() < until {
        lapce.settle();
        let outline = lapce.snapshot();
        assert!(
            !has_node(&outline, "Label value=\"main*\"")
                && !has_node(&outline, "Label value=\"changed.txt\"")
                && !has_node(&outline, "Label value=\"kept.txt\""),
            "a change mark or a changed file shows; outline:\n{outline}"
        );
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}

fn the_server_listens_on_loopback_and_needs_its_token() {
    let mut lapce = Lapce::start(repository(false));
    lapce.settle();
    let (url, _) = lapce.server();
    assert!(url.starts_with("http://127.0.0.1:"), "{url}");
    let refused = reqwest::blocking::Client::builder()
        .no_proxy()
        .build()
        .unwrap()
        .post(url)
        .header("Accept", "application/json, text/event-stream")
        .json(&serde_json::json!({ "jsonrpc": "2.0", "id": 9, "method": "tools/list" }))
        .send()
        .unwrap()
        .status();
    assert_eq!(refused, reqwest::StatusCode::UNAUTHORIZED);
}

/// Every file under `dir`, relative to it.
#[cfg(feature = "automation")]
fn files(dir: &std::path::Path) -> Vec<String> {
    let mut found: Vec<String> = walkdir(dir)
        .into_iter()
        .filter(|path| !path.is_dir())
        .map(|path| path.strip_prefix(dir).unwrap().display().to_string())
        .collect();
    found.sort();
    found
}

#[cfg(feature = "automation")]
fn the_token_stays_out_of_the_profile_folder() {
    let mut lapce = Lapce::start(repository(false));
    lapce.wait_for("the explorer lists the files", |o| {
        has_node(o, "Label value=\"kept.txt\"")
    });
    assert!(
        lapce.process().try_wait().unwrap().is_none(),
        "lapce left the foreground"
    );
    let token = lapce.server().1.to_string();
    lapce.quit();
    let profile = lapce.fixture.profile();
    let names = files(profile);
    assert!(
        names.iter().any(|name| name.starts_with("data/logs/")),
        "no log in {profile:?}: {names:?}"
    );
    for name in names {
        // The single-instance socket is not a file that can be read.
        let Ok(bytes) = std::fs::read(profile.join(&name)) else {
            continue;
        };
        assert!(
            !String::from_utf8_lossy(&bytes).contains(&token),
            "the token is in {name}"
        );
    }
}

#[cfg(feature = "automation")]
fn an_automation_lapce_on_a_profile_in_use_opens_its_own_window_and_server() {
    let fixture = repository(false);
    let mut first = Lapce::start(fixture.clone());
    first.wait_for("the first window", |o| {
        has_node(o, "Label value=\"kept.txt\"")
    });
    let mut second = Lapce::start(fixture);
    assert_ne!(first.server().0, second.server().0);
    second.wait_for("the second window", |o| {
        has_node(o, "Label value=\"kept.txt\"")
    });
    assert_eq!(first.windows().len(), 1, "the first Lapce's windows");
    assert_eq!(second.windows().len(), 1, "the second Lapce's windows");
}

fn a_setting_changed_from_the_palette_is_saved_to_the_profile() {
    let mut lapce =
        Lapce::start(repository(false).settings("[core]\nmodal = true\n"));
    lapce.wait_for("modal editing from the profile's settings", |o| {
        has_node(o, "Label value=\"Normal\"")
    });
    lapce.run_command("Disable Modal Editing");
    // The headless backend runs no config watcher, so the saved file is what both can see.
    let settings = lapce.fixture.profile().join("config").join("settings.toml");
    lapce.wait_until("modal = false in the profile's settings.toml", || {
        std::fs::read_to_string(&settings).is_ok_and(|s| s.contains("modal = false"))
    });
}

#[cfg(feature = "automation")]
fn a_run_writes_only_to_its_profile_folder_and_its_settings_take_effect() {
    let mut lapce =
        Lapce::start(repository(false).settings("[core]\nmodal = true\n"));
    lapce.wait_for("modal editing from the profile's settings", |o| {
        has_node(o, "Label value=\"Normal\"")
    });
    lapce.run_command("Disable Modal Editing");
    lapce.wait_for("modal editing off", |o| {
        !has_node(o, "Label value=\"Normal\"")
    });
    lapce.quit();
    let git = [".git/", "changed.txt", "kept.txt"];
    let workspace = files(lapce.fixture.workspace());
    assert!(
        workspace
            .iter()
            .all(|f| git.iter().any(|g| f.starts_with(g))),
        "written to the workspace: {workspace:?}"
    );
}

#[cfg(all(feature = "automation", target_os = "linux"))]
fn a_lapce_on_another_profile_opens_its_own_window() {
    let mut first = Lapce::start(repository(false));
    first.wait_for("the first window", |o| {
        has_node(o, "Label value=\"kept.txt\"")
    });
    // Without --automation, which implies --new: a Lapce that finds a running instance on its
    // profile's socket hands its paths over and exits.
    let other = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let mut second = std::process::Command::new(env!("CARGO_BIN_EXE_lapce"))
        .args(["--offline", "--disable-plugins", "--wait", "--profile-dir"])
        .arg(other.path())
        .arg(first.fixture.workspace())
        .env("HOME", home.path())
        .env("XDG_CONFIG_HOME", home.path())
        .env("XDG_DATA_HOME", home.path())
        .env("XDG_CACHE_HOME", home.path())
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .start()
        .expect("lapce starts");
    let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while std::time::Instant::now() < until {
        let running = second.try_wait().unwrap().is_none();
        let windows = first.windows().len();
        if !running || windows != 1 {
            let _ = second.kill();
        }
        assert!(
            running,
            "the second lapce exited, handing its paths to the first"
        );
        assert_eq!(windows, 1, "the first Lapce's windows");
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
    let _ = second.kill();
    let _ = second.wait();
}

fn a_file_opened_by_its_accessibility_click_shows_its_tab() {
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    lapce.settle();
    let label = "Label value=\"a.txt\"";
    let outline = lapce.snapshot();
    assert_eq!(
        count_nodes(&outline, label),
        1,
        "a.txt in the explorer only"
    );
    let node = find_node(&outline, label)
        .and_then(node_id)
        .unwrap_or_else(|| panic!("no {label}; outline:\n{outline}"));
    lapce.click(node);
    lapce.settle();
    let outline = lapce.snapshot();
    assert!(
        count_nodes(&outline, label) > 1,
        "a.txt opened no tab; outline:\n{outline}"
    );
}

#[cfg(all(feature = "automation", target_os = "linux"))]
fn the_login_shell_runs_without_automation_and_not_with_it() {
    use std::os::unix::fs::PermissionsExt;
    let scripts = tempfile::tempdir().unwrap();
    let marker = scripts.path().join("ran");
    let shell = scripts.path().join("shell");
    std::fs::write(
        &shell,
        format!("#!/bin/sh\ntouch '{}'\nexec printenv\n", marker.display()),
    )
    .unwrap();
    std::fs::set_permissions(&shell, std::fs::Permissions::from_mode(0o755))
        .unwrap();
    let shell = shell.to_str().unwrap();

    let mut lapce =
        Lapce::start(Fixture::new().file("a.txt", "alpha\n").env("SHELL", shell));
    lapce.wait_for("the explorer lists a.txt", |o| {
        has_node(o, "Label value=\"a.txt\"")
    });
    assert!(
        !marker.exists(),
        "Lapce under --automation ran the login shell"
    );

    let profile = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let mut plain = std::process::Command::new(env!("CARGO_BIN_EXE_lapce"))
        .args(["--offline", "--disable-plugins", "--wait", "--profile-dir"])
        .arg(profile.path())
        .arg(lapce.fixture.workspace())
        .env("SHELL", shell)
        .env("HOME", home.path())
        .env("XDG_CONFIG_HOME", home.path())
        .env("XDG_DATA_HOME", home.path())
        .env("XDG_CACHE_HOME", home.path())
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .start()
        .expect("lapce starts");
    let until = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while !marker.exists() && std::time::Instant::now() < until {
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    let _ = plain.kill();
    let _ = plain.wait();
    assert!(
        marker.exists(),
        "Lapce without --automation did not run the login shell"
    );
}

fn ime_text_reaches_the_focused_editor() {
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    lapce.settle();
    lapce.click_node("Label value=\"a.txt\"");
    lapce.settle();
    lapce.focus_editor();
    lapce.press_command_key("End", &[]);
    lapce.settle();
    lapce.type_text("你好");
    lapce.type_text("é");
    lapce.settle();
    lapce.type_keys("k");
    lapce.settle();
    lapce.press_command_key("s", &[]);
    lapce.settle();
    assert_eq!(
        std::fs::read_to_string(lapce.fixture.workspace().join("a.txt")).unwrap(),
        "alpha\n你好ék",
        "a.txt saved"
    );
}

/// The node AccessKit reports as focused, if any.
fn focused(outline: &str) -> Option<&str> {
    nodes(outline).find(|node| node.split_whitespace().any(|word| word == "focused"))
}

/// Asserts the focused node starts with `role_and_name`, printing the outline if not.
pub fn assert_focused(lapce: &mut Lapce, role_and_name: &str, after: &str) {
    let outline = lapce.snapshot();
    assert!(
        focused(&outline).is_some_and(|node| node.starts_with(role_and_name)),
        "after {after}, the focused node is {role_and_name}, not {:?}; outline:\n{outline}",
        focused(&outline)
    );
}

fn the_focused_node_follows_lapce_focus_through_the_palette() {
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    lapce.settle();
    lapce.click_node("Label value=\"a.txt\"");
    lapce.settle();
    lapce.focus_editor();
    lapce.settle();
    assert_focused(&mut lapce, "MultilineTextInput", "opening a.txt");
    lapce.press_command_key("p", &["shift"]);
    lapce.settle();
    assert_focused(&mut lapce, "TextInput", "opening the palette");
    lapce.press_key("Escape", &[]);
    lapce.settle();
    assert_focused(&mut lapce, "MultilineTextInput", "closing the palette");
}

/// Lapce's focus in the first window tab. Headless only.
pub fn lapce_focus(lapce: &Lapce) -> lapce_app::window_tab::Focus {
    use floem::reactive::SignalGet;
    lapce.with_app(|app| {
        let windows = app.windows.get_untracked();
        let window = windows.values().next().expect("a window");
        let tabs = window.window_tabs.get_untracked();
        let (_, tab) = tabs.iter().next().expect("a window tab");
        tab.common.focus.get_untracked()
    })
}

/// Runs `change` on the first window tab, on the main thread. Headless only.
pub fn with_first_tab(
    lapce: &mut Lapce,
    change: impl FnOnce(&lapce_app::window_tab::WindowTabData) + Send + 'static,
) {
    use floem::reactive::SignalGet;
    lapce.with_app(move |app| {
        let windows = app.windows.get_untracked();
        let window = windows.values().next().expect("a window");
        let tabs = window.window_tabs.get_untracked();
        let (_, tab) = tabs.iter().next().expect("a window tab");
        change(tab);
    });
    lapce.settle();
}

/// The focused node's id, failing if nothing is focused.
fn focused_id(lapce: &mut Lapce) -> u64 {
    let outline = lapce.snapshot();
    focused(&outline)
        .and_then(node_id)
        .unwrap_or_else(|| panic!("a focused node; outline:\n{outline}"))
}

/// Opens a.txt from the explorer and clicks into its editor.
fn editor_on_a_txt(lapce: &mut Lapce) {
    lapce.settle();
    lapce.click_node("Label value=\"a.txt\"");
    lapce.settle();
    lapce.focus_editor();
    assert_focused(lapce, "MultilineTextInput", "clicking into a.txt");
}

fn the_focused_node_follows_find_open_and_close() {
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    editor_on_a_txt(&mut lapce);
    lapce.press_command_key("f", &[]);
    lapce.settle();
    assert_focused(&mut lapce, "TextInput \"Find\"", "opening find");
    lapce.click_node("Button \"Toggle Replace\"");
    lapce.settle();
    lapce.press_key("Tab", &[]);
    lapce.settle();
    assert_focused(
        &mut lapce,
        "TextInput \"Replace\"",
        "Tab to the replace input",
    );
    lapce.press_key("Tab", &["shift"]);
    lapce.settle();
    assert_focused(
        &mut lapce,
        "TextInput \"Find\"",
        "Shift+Tab back to the find input",
    );
    lapce.press_key("Escape", &[]);
    lapce.settle();
    assert_focused(&mut lapce, "MultilineTextInput", "closing find");
}

/// The two splits' editors, left first, after `Split Vertical` from a.txt.
fn two_splits(lapce: &mut Lapce) -> Vec<(u64, (f64, f64, f64, f64))> {
    editor_on_a_txt(lapce);
    lapce.run_command("Split Vertical");
    let outline = lapce.snapshot();
    let mut editors: Vec<(u64, (f64, f64, f64, f64))> = nodes(&outline)
        .filter(|node| node.starts_with("MultilineTextInput"))
        .filter_map(|node| Some((node_id(node)?, bounds(node)?)))
        .collect();
    editors.sort_by(|a, b| a.1.0.total_cmp(&b.1.0));
    assert_eq!(editors.len(), 2, "two splits; outline:\n{outline}");
    editors
}

fn the_focused_node_follows_find_in_the_active_split() {
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    let editors = two_splits(&mut lapce);
    for (index, side) in [(1, "right"), (0, "left")] {
        let (id, (x, y, _, _)) = editors[index];
        lapce.click_at(x + 30.0, y + 10.0);
        lapce.settle();
        assert_eq!(focused_id(&mut lapce), id, "a click into the {side} split");
        lapce.press_command_key("f", &[]);
        lapce.settle();
        let outline = lapce.snapshot();
        let mut finds: Vec<(f64, &str)> = nodes(&outline)
            .filter(|node| node.starts_with("TextInput \"Find\""))
            .filter_map(|node| Some((bounds(node)?.0, node)))
            .collect();
        finds.sort_by(|a, b| a.0.total_cmp(&b.0));
        assert_eq!(
            finds.len(),
            2,
            "a find input per split; outline:\n{outline}"
        );
        assert_eq!(
            focused(&outline),
            Some(finds[index].1),
            "find in the {side} split focuses that split's find input; outline:\n{outline}"
        );
        lapce.press_key("Escape", &[]);
        lapce.settle();
    }
    let (_, (x, y, _, _)) = editors[1];
    lapce.click_at(x + 30.0, y + 10.0);
    lapce.settle();
    lapce.run_command("Split Close");
    lapce.focus_editor();
    lapce.settle();
    lapce.press_command_key("f", &[]);
    lapce.settle();
    assert_focused(
        &mut lapce,
        "TextInput \"Find\"",
        "find in the split left after the other closed",
    );
}

fn the_focused_node_follows_the_split_focus_commands() {
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    let editors = two_splits(&mut lapce);
    lapce.run_command("Split Left");
    assert_eq!(focused_id(&mut lapce), editors[0].0, "after Split Left");
    lapce.run_command("Split Right");
    assert_eq!(focused_id(&mut lapce), editors[1].0, "after Split Right");
}

fn the_focused_node_follows_each_panel_focus_command() {
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    editor_on_a_txt(&mut lapce);
    for (command, target) in [
        ("Toggle File Explorer Focus", "Group \"File Explorer\""),
        ("Toggle Problem Focus", "Group \"Problems\""),
        ("Toggle Search Focus", "TextInput \"Search\""),
        ("Toggle Plugin Focus", "TextInput \"Search extensions\""),
        ("Toggle Terminal Focus", "Terminal \"Terminal\""),
    ] {
        lapce.run_command(command);
        assert_focused(&mut lapce, target, command);
        lapce.focus_editor();
        assert_focused(
            &mut lapce,
            "MultilineTextInput",
            &format!("a click into the editor after {command}"),
        );
    }
}

fn the_focused_node_follows_the_about_popup() {
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    editor_on_a_txt(&mut lapce);
    lapce.run_command("About Lapce");
    assert_focused(&mut lapce, "Dialog \"About Lapce\"", "opening about");
    lapce.press_key("Escape", &[]);
    lapce.settle();
    assert_focused(&mut lapce, "MultilineTextInput", "closing about");
}

fn the_focused_node_follows_an_alert_shown_and_dismissed() {
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    editor_on_a_txt(&mut lapce);
    lapce.type_keys("x");
    lapce.settle();
    lapce.press_command_key("w", &[]);
    lapce.settle();
    assert_focused(
        &mut lapce,
        "AlertDialog \"Do you want to save the changes you made to a.txt?\"",
        "closing a changed file",
    );
    assert!(has_warning(&lapce.snapshot()));
    lapce.click_node("Label value=\"Cancel\"");
    lapce.settle();
    assert_focused(&mut lapce, "MultilineTextInput", "cancelling the alert");
}

fn the_focused_node_follows_a_diff_editors_side() {
    let mut lapce = Lapce::start(repository(true));
    open_a_diff_editor(&mut lapce);
    let outline = lapce.snapshot();
    let mut sides: Vec<(u64, f64)> = nodes(&outline)
        .filter(|node| node.starts_with("MultilineTextInput"))
        .filter_map(|node| Some((node_id(node)?, bounds(node)?.0)))
        // The source control panel's commit message editor is left of the editors.
        .filter(|(_, x)| *x > 300.0)
        .collect();
    sides.sort_by(|a, b| a.1.total_cmp(&b.1));
    assert_eq!(sides.len(), 2, "two sides; outline:\n{outline}");
    for (id, _) in [sides[1], sides[0]] {
        let (x, y, _, _) = nodes(&outline)
            .find(|node| node_id(node) == Some(id))
            .and_then(bounds)
            .unwrap();
        lapce.click_at(x + 30.0, y + 10.0);
        lapce.settle();
        assert_eq!(focused_id(&mut lapce), id, "the clicked side is focused");
    }
}

fn a_click_on_the_status_bar_leaves_the_editor_focused() {
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    editor_on_a_txt(&mut lapce);
    let editor = focused_id(&mut lapce);
    lapce.click_at(200.0, 588.0);
    lapce.settle();
    assert_eq!(focused_id(&mut lapce), editor, "the editor after the click");
}

fn a_click_into_a_panel_that_takes_focus_focuses_its_target() {
    use lapce_app::{panel::kind::PanelKind, window_tab::Focus};
    let headless =
        crate::driver::Backend::from_env() == crate::driver::Backend::Headless;
    let mut lapce = Lapce::start(repository(true));
    lapce.wait_for("the explorer lists kept.txt", |o| {
        has_node(o, "Label value=\"kept.txt\"")
    });
    lapce.click_node("Label value=\"kept.txt\"");
    lapce.settle();
    let outline = lapce.snapshot();
    let in_explorer =
        subtree(&outline, "Group \"File Explorer\"").is_some_and(|under| {
            under.iter().any(|node| Some(*node) == focused(&outline))
        });
    assert!(
        in_explorer,
        "after a click in the explorer, the focused node is in it; outline:\n{outline}"
    );
    if headless {
        assert_eq!(lapce_focus(&lapce), Focus::Panel(PanelKind::FileExplorer));
    }
    lapce.focus_terminal();
    assert_focused(
        &mut lapce,
        "Terminal \"Terminal\"",
        "a click in the terminal",
    );
    if headless {
        assert_eq!(lapce_focus(&lapce), Focus::Panel(PanelKind::Terminal));
    }
    for (panel, input, focus) in [
        ("Search", "TextInput \"Search\"", PanelKind::Search),
        (
            "Plugins",
            "TextInput \"Search extensions\"",
            PanelKind::Plugin,
        ),
    ] {
        lapce.click_panel_switcher(panel);
        lapce.settle();
        lapce.click_node(input);
        lapce.settle();
        assert_focused(&mut lapce, input, &format!("a click in {panel}"));
        if headless {
            assert_eq!(lapce_focus(&lapce), Focus::Panel(focus));
        }
    }
    lapce.open_source_control();
    lapce.settle();
    let outline = lapce.snapshot();
    let (x, y, w, h) = nodes(&outline)
        .find(|node| node.starts_with("MultilineTextInput"))
        .and_then(bounds)
        .unwrap_or_else(|| panic!("the commit message editor; outline:\n{outline}"));
    lapce.click_at(x + w / 2.0, y + h / 2.0);
    lapce.settle();
    assert_focused(
        &mut lapce,
        "MultilineTextInput",
        "a click in Source Control",
    );
    if headless {
        assert_eq!(lapce_focus(&lapce), Focus::Panel(PanelKind::SourceControl));
    }
}

fn a_click_into_the_problem_panel_leaves_the_editor_focused() {
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    editor_on_a_txt(&mut lapce);
    // Showing the panel from its switcher focuses it; clicking into the editor then makes the
    // workbench Lapce's focus again.
    lapce.click_panel_switcher("Problems");
    lapce.settle();
    lapce.focus_editor();
    let editor = focused_id(&mut lapce);
    lapce.focus_terminal();
    assert_eq!(
        focused_id(&mut lapce),
        editor,
        "the editor after a click in the problem panel"
    );
}

fn the_focused_node_follows_a_click_into_the_other_split() {
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    editor_on_a_txt(&mut lapce);
    lapce.run_command("Split Vertical");
    let outline = lapce.snapshot();
    let mut editors: Vec<(u64, (f64, f64, f64, f64))> = nodes(&outline)
        .filter(|node| node.starts_with("MultilineTextInput"))
        .filter_map(|node| Some((node_id(node)?, bounds(node)?)))
        .collect();
    editors.sort_by(|a, b| a.1.0.total_cmp(&b.1.0));
    assert_eq!(editors.len(), 2, "two splits; outline:\n{outline}");
    for (id, (x, y, _, _)) in [editors[0], editors[1]] {
        lapce.click_at(x + 30.0, y + 10.0);
        lapce.settle();
        let outline = lapce.snapshot();
        assert_eq!(
            focused(&outline).and_then(node_id),
            Some(id),
            "the clicked split's editor, at {x},{y}; outline:\n{outline}"
        );
    }
}

fn a_settings_input_keeps_focus_across_a_save() {
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    editor_on_a_txt(&mut lapce);
    lapce.run_command("Open Settings");
    let outline = lapce.snapshot();
    let input = nodes(&outline)
        .find(|node| node.starts_with("TextInput") && bounds(node).is_some())
        .unwrap_or_else(|| panic!("a settings input; outline:\n{outline}"));
    let id = node_id(input).unwrap();
    lapce.click(id);
    lapce.settle();
    lapce.type_keys("1");
    lapce.settle();
    assert_eq!(focused_id(&mut lapce), id, "the input after typing");
    lapce.press_command_key("s", &[]);
    lapce.settle();
    assert_eq!(focused_id(&mut lapce), id, "the input after a save");
}

fn a_settings_dropdown_opens_its_list() {
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    lapce.settle();
    lapce.run_command("Open Settings");
    let current = "Label value=\"Lapce Dark\"";
    lapce.scroll_into_view(current);
    lapce.settle();
    lapce.click_node(current);
    lapce.settle();
    lapce.wait_for("the colour theme list shows Lapce Light", |o| {
        has_node(o, "Label value=\"Lapce Light\"")
    });
}

/// The middle of the "Core: Color Theme" box, whose list is open.
fn box_of_the_open_color_themes(lapce: &mut Lapce) -> (f64, f64) {
    lapce.settle();
    lapce.run_command("Open Settings");
    open_color_theme_list(lapce);
    let outline = lapce.snapshot();
    let label = find_node(&outline, "Label value=\"Lapce Dark\"");
    let (x, y, w, h) = label.and_then(bounds).unwrap();
    (x + w / 2.0, y + h / 2.0)
}

fn lists_color_themes(lapce: &mut Lapce) -> bool {
    lapce.settle();
    has_node(&lapce.snapshot(), "Label value=\"Lapce Light\"")
}

fn a_click_on_the_box_of_an_open_settings_list_closes_it() {
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    let (x, y) = box_of_the_open_color_themes(&mut lapce);
    lapce.pointer_down("primary", x, y);
    assert!(lists_color_themes(&mut lapce), "while the button is down");
    lapce.pointer_up("primary", x, y);
    assert!(!lists_color_themes(&mut lapce), "after the click");
    lapce.click_at(x, y);
    assert!(lists_color_themes(&mut lapce), "after one more click");
}

fn space_opens_a_list_in_the_settings() {
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    let (x, y) = box_of_the_open_color_themes(&mut lapce);
    lapce.click_at(x, y);
    assert!(!lists_color_themes(&mut lapce), "after a click on its box");
    lapce.press_key("Space", &[]);
    assert!(lists_color_themes(&mut lapce), "after Space");
}

fn an_open_settings_list_closes_when_neither_it_nor_its_box_has_the_focus() {
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    let on_the_box = box_of_the_open_color_themes(&mut lapce);
    let list = focused_id(&mut lapce);
    lapce.press_key("Tab", &["shift"]);
    assert!(lists_color_themes(&mut lapce), "with the focus on the box");
    let (x, y, w, h) = focused_bounds(&mut lapce);
    let the_box = floem::kurbo::Rect::new(x, y, x + w, y + h);
    assert!(
        the_box.contains(floem::kurbo::Point::from(on_the_box)),
        "{the_box}"
    );
    lapce.press_key("Tab", &[]);
    lapce.settle();
    assert_eq!(focused_id(&mut lapce), list, "Tab from the box");
    lapce.press_key("Tab", &[]);
    assert!(
        !lists_color_themes(&mut lapce),
        "with the focus past the list"
    );
    let next = focused_id(&mut lapce);
    assert!(in_settings(&lapce.snapshot(), next), "Tab from the list");
    // Tab scrolls to the next setting, and the box goes with the page.
    lapce.settle();
    let outline = lapce.snapshot();
    let the_box = find_node(&outline, "ComboBox \"Core: Color Theme\"");
    let (_, y, _, h) = the_box.and_then(bounds).unwrap();
    let below = focused_bounds(&mut lapce).1 - (y + h);
    assert!((0.0..200.0).contains(&below), "{below} below the box");
}

fn focused_bounds(lapce: &mut Lapce) -> (f64, f64, f64, f64) {
    let id = focused_id(lapce);
    let outline = lapce.snapshot();
    bounds(&node_by_id(&outline, id)).unwrap()
}

fn the_focused_node_follows_rename_and_code_action() {
    use lapce_app::{code_action::CodeActionStatus, window_tab::Focus};
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    editor_on_a_txt(&mut lapce);
    with_first_tab(&mut lapce, |tab| {
        use floem::reactive::SignalUpdate;
        tab.rename.active.set(true);
        tab.common.focus.set(Focus::Rename);
    });
    assert_focused(&mut lapce, "TextInput \"Rename\"", "showing rename");
    with_first_tab(&mut lapce, |tab| {
        use floem::reactive::SignalUpdate;
        tab.rename.active.set(false);
        tab.common.focus.set(Focus::Workbench);
    });
    assert_focused(&mut lapce, "MultilineTextInput", "closing rename");
    with_first_tab(&mut lapce, |tab| {
        use floem::reactive::{SignalGet, SignalUpdate};
        tab.code_action
            .get_untracked()
            .status
            .set(CodeActionStatus::Active);
        tab.common.focus.set(Focus::CodeAction);
    });
    assert_focused(
        &mut lapce,
        "ListBox \"Code Actions\"",
        "showing code actions",
    );
    with_first_tab(&mut lapce, |tab| {
        use floem::reactive::{SignalGet, SignalUpdate};
        tab.code_action
            .get_untracked()
            .status
            .set(CodeActionStatus::Inactive);
        tab.common.focus.set(Focus::Workbench);
    });
    assert_focused(&mut lapce, "MultilineTextInput", "closing code actions");
}

fn a_key_that_opens_the_palette_ends_an_explorer_rename() {
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    lapce.settle();
    lapce.click_node("Label value=\"a.txt\"");
    lapce.settle();
    lapce.run_command("Rename File");
    assert_focused(&mut lapce, "TextInput \"Rename\"", "starting the rename");
    lapce.press_command_key("s", &[]);
    lapce.settle();
    assert_focused(
        &mut lapce,
        "TextInput \"Rename\"",
        "a save during the rename",
    );
    assert!(naming(&lapce), "the rename is open after the save");
    lapce.press_command_key("p", &["shift"]);
    lapce.settle();
    assert_focused(&mut lapce, "TextInput", "opening the palette");
    assert!(!naming(&lapce), "the rename ended");
}

fn a_window_with_nothing_focused_focuses_the_target() {
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    editor_on_a_txt(&mut lapce);
    with_first_tab(&mut lapce, |tab| {
        tab.focus_target_view()
            .expect("the editor is shown")
            .clear_focus();
    });
    assert_focused(&mut lapce, "MultilineTextInput", "floem clearing focus");
}

/// Leaves nothing focused in floem, with Lapce's own focus where it is. Lapce focuses its target
/// whenever nothing is focused, so the target becomes a view in no window, which cannot take
/// focus.
fn focus_nothing(lapce: &mut Lapce) {
    with_first_tab(lapce, |tab| {
        let target = tab.focus_target().expect("Lapce has a target");
        let shown = tab.focus_target_view().expect("the target is shown");
        tab.common
            .focus_targets
            .register(target, floem::ViewId::new());
        shown.clear_focus();
    });
    assert_nothing_focused(lapce);
}

#[track_caller]
fn assert_nothing_focused(lapce: &mut Lapce) {
    let outline = lapce.snapshot();
    assert_eq!(
        focused(&outline),
        None,
        "nothing is focused; outline:\n{outline}"
    );
}

/// The active editor's text.
pub fn active_editor_text(lapce: &Lapce) -> String {
    use floem::reactive::SignalGet;
    tab_editor_text(lapce, |tab| {
        tab.main_split
            .active_editor
            .get_untracked()
            .expect("an active editor")
    })
}

fn with_nothing_focused_and_lapce_in_the_explorer_a_shortcut_runs_once_and_typing_changes_no_editor()
 {
    use floem::reactive::SignalGet;

    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    editor_on_a_txt(&mut lapce);
    lapce.press_command_key("e", &["shift"]);
    lapce.settle();
    with_first_tab(&mut lapce, |tab| {
        assert_eq!(
            tab.focus_target(),
            Some(lapce_app::focus_target::FocusTarget::Panel(
                lapce_app::panel::kind::PanelKind::FileExplorer
            ))
        );
    });
    focus_nothing(&mut lapce);

    lapce.press_key("x", &[]);
    lapce.settle();
    assert_eq!(active_editor_text(&lapce), "alpha\n");

    assert_nothing_focused(&mut lapce);
    let scale = |lapce: &mut Lapce| {
        lapce.with_app(|app| {
            let windows = app.windows.get_untracked();
            let window = windows.values().next().expect("a window");
            window.window_scale.get_untracked()
        })
    };
    let before = scale(&mut lapce);
    lapce.press_command_key("=", &[]);
    lapce.settle();
    let steps = (scale(&mut lapce) - before) / 0.1;
    assert!((steps - 1.0).abs() < 1e-6, "Zoom In ran once, not {steps}");
}

fn with_nothing_focused_a_typed_character_goes_once_into_the_editor_lapce_has_focused()
 {
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    editor_on_a_txt(&mut lapce);
    focus_nothing(&mut lapce);
    lapce.press_key("x", &[]);
    lapce.settle();
    assert_eq!(active_editor_text(&lapce).matches('x').count(), 1);
}

fn picking_a_settings_dropdown_item_hands_focus_to_the_settings_tab() {
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    lapce.settle();
    lapce.run_command("Open Settings");
    let current = "Label value=\"Lapce Dark\"";
    lapce.scroll_into_view(current);
    lapce.settle();
    lapce.click_node(current);
    lapce.settle();
    lapce.wait_for("the colour theme list shows Lapce Light", |outline| {
        has_node(outline, "Label value=\"Lapce Light\"")
    });
    lapce.click_node("Label value=\"Lapce Light\"");
    lapce.settle();
    let outline = lapce.snapshot();
    let picked = "ComboBox \"Core: Color Theme\" value=\"Lapce Light\"";
    assert!(has_node(&outline, picked), "{picked} in:\n{outline}");
    let in_settings = focused(&outline).is_some_and(|node| {
        node.starts_with("Group \"Settings\"")
            || subtree(&outline, "Group \"Settings\"")
                .is_some_and(|under| under.contains(&node))
    });
    assert!(
        in_settings,
        "after picking an item, the focused node is in the Settings tab, not {:?}; outline:\n{outline}",
        focused(&outline)
    );
    lapce.press_command_key("p", &["shift"]);
    lapce.settle();
    assert_focused(
        &mut lapce,
        "TextInput",
        "opening the palette after the pick",
    );
}

/// Runs `read` on the first window tab, on the main thread, and returns what it gives. Headless
/// only.
pub fn read_first_tab<T: Send + 'static>(
    lapce: &Lapce,
    read: impl FnOnce(&lapce_app::window_tab::WindowTabData) -> T + Send + 'static,
) -> T {
    use floem::reactive::SignalGet;
    lapce.with_app(move |app| {
        let windows = app.windows.get_untracked();
        let window = windows.values().next().expect("a window");
        let tabs = window.window_tabs.get_untracked();
        let (_, tab) = tabs.iter().next().expect("a window tab");
        read(tab)
    })
}

/// Moves floem's focus, with no click, to the view `target` is shown in. Headless only.
fn request_focus_on(
    lapce: &mut Lapce,
    target: impl FnOnce(
        &lapce_app::window_tab::WindowTabData,
    ) -> lapce_app::focus_target::FocusTarget
    + Send
    + 'static,
) {
    with_first_tab(lapce, move |tab| {
        let target = target(tab);
        tab.common
            .focus_targets
            .view(&target)
            .unwrap_or_else(|| panic!("{target:?} is shown"))
            .request_focus();
    });
}

/// Counts Lapce's writes to its focus state in the first window tab from now on. Headless only.
fn count_focus_writes(
    lapce: &mut Lapce,
) -> std::sync::Arc<std::sync::atomic::AtomicUsize> {
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };
    let writes = Arc::new(AtomicUsize::new(0));
    let counted = writes.clone();
    with_first_tab(lapce, move |tab| {
        use floem::reactive::SignalTrack;
        let focus = tab.common.focus;
        tab.scope.create_effect(move |_| {
            focus.track();
            counted.fetch_add(1, Ordering::SeqCst);
        });
    });
    writes.store(0, Ordering::SeqCst);
    writes
}

/// Moves floem's focus to `target` with no click and asserts Lapce's focus becomes `expected`
/// in one round of updates: written at most once, and a further settle moves neither focus.
#[track_caller]
fn assert_floem_move_sets(
    lapce: &mut Lapce,
    what: &str,
    target: impl FnOnce(
        &lapce_app::window_tab::WindowTabData,
    ) -> lapce_app::focus_target::FocusTarget
    + Send
    + 'static,
    expected: lapce_app::window_tab::Focus,
) {
    use std::sync::atomic::Ordering;
    let writes = count_focus_writes(lapce);
    request_focus_on(lapce, target);
    assert_eq!(lapce_focus(lapce), expected, "Lapce's focus after {what}");
    let written = writes.load(Ordering::SeqCst);
    assert!(
        written <= 1,
        "after {what}, Lapce's focus is written at most once, not {written} times"
    );
    let focused = focused_id(lapce);
    lapce.settle();
    assert_eq!(
        focused_id(lapce),
        focused,
        "after {what}, a further settle leaves floem's focus"
    );
    assert_eq!(
        writes.load(Ordering::SeqCst),
        written,
        "after {what}, a further settle leaves Lapce's focus"
    );
}

/// The active editor tab of the first window tab and the child it shows. Headless only.
fn active_tab_child(
    lapce: &Lapce,
) -> Option<(
    lapce_app::id::EditorTabId,
    lapce_app::editor_tab::EditorTabChild,
)> {
    read_first_tab(lapce, |tab| {
        use floem::reactive::{SignalGet, SignalWith};
        let id = tab.main_split.active_editor_tab.get_untracked()?;
        let editor_tab = tab
            .main_split
            .editor_tabs
            .with_untracked(|tabs| tabs.get(&id).copied())?;
        let child = editor_tab.with_untracked(|editor_tab| {
            editor_tab
                .children
                .get(editor_tab.active)
                .map(|(_, _, child)| child.clone())
        })?;
        Some((id, child))
    })
}

fn a_floem_focus_move_to_the_search_input_makes_search_lapces_focus() {
    use lapce_app::{panel::kind::PanelKind, window_tab::Focus};
    let headless =
        crate::driver::Backend::from_env() == crate::driver::Backend::Headless;
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    editor_on_a_txt(&mut lapce);
    lapce.click_panel_switcher("Search");
    lapce.settle();
    lapce.focus_editor();
    assert_focused(&mut lapce, "MultilineTextInput", "a click into a.txt");
    let outline = lapce.snapshot();
    let input = find_node(&outline, "TextInput \"Search\"")
        .and_then(node_id)
        .unwrap_or_else(|| panic!("the search input; outline:\n{outline}"));
    lapce.focus(input);
    lapce.settle();
    assert_focused(
        &mut lapce,
        "TextInput \"Search\"",
        "floem focusing the search input",
    );
    if headless {
        assert_eq!(lapce_focus(&lapce), Focus::Panel(PanelKind::Search));
    }
    lapce.type_keys("alp");
    lapce.settle();
    let outline = lapce.snapshot();
    assert!(
        find_node(&outline, "TextInput \"Search\"")
            .is_some_and(|node| node.contains("value=\"alp\"")),
        "typing reaches the search input; outline:\n{outline}"
    );
}

fn floem_focus_moved_into_another_editor_tab_makes_it_active() {
    use lapce_app::{
        editor_tab::EditorTabChild, focus_target::FocusTarget, window_tab::Focus,
    };
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    editor_on_a_txt(&mut lapce);
    let (left_tab, left_child) = active_tab_child(&lapce).expect("a.txt's tab");
    let EditorTabChild::Editor(left_editor) = left_child else {
        panic!("a.txt's tab shows an editor, not {left_child:?}");
    };
    lapce.run_command("Split Vertical");
    let (right_tab, right_child) = read_first_tab(&lapce, move |tab| {
        use floem::reactive::SignalWith;
        tab.main_split.editor_tabs.with_untracked(|tabs| {
            let (id, editor_tab) = tabs
                .iter()
                .find(|(id, _)| **id != left_tab)
                .expect("the split's tab");
            let child = editor_tab.with_untracked(|editor_tab| {
                editor_tab.children[editor_tab.active].2.clone()
            });
            (*id, child)
        })
    });
    let EditorTabChild::Editor(right_editor) = right_child else {
        panic!("the split shows an editor, not {right_child:?}");
    };
    assert_floem_move_sets(
        &mut lapce,
        "a move into the right split",
        move |_| FocusTarget::Editor(right_editor),
        Focus::Workbench,
    );
    assert_eq!(
        active_tab_child(&lapce),
        Some((right_tab, EditorTabChild::Editor(right_editor))),
        "the right split's tab is active"
    );
    lapce.run_command("Open Settings");
    let (settings_tab, settings) =
        active_tab_child(&lapce).expect("the settings tab");
    assert!(
        matches!(settings, EditorTabChild::Settings(_)),
        "Open Settings shows settings, not {settings:?}"
    );
    assert_floem_move_sets(
        &mut lapce,
        "a move into the left split",
        move |_| FocusTarget::Editor(left_editor),
        Focus::Workbench,
    );
    assert_eq!(
        active_tab_child(&lapce),
        Some((left_tab, EditorTabChild::Editor(left_editor))),
        "the left split's tab is active"
    );
    let shown = settings.clone();
    assert_floem_move_sets(
        &mut lapce,
        "a move into the settings tab",
        move |_| FocusTarget::EditorTabChild(shown),
        Focus::Workbench,
    );
    assert_eq!(
        active_tab_child(&lapce),
        Some((settings_tab, settings)),
        "the settings tab is active"
    );
}

fn floem_focus_moved_into_a_diff_side_focuses_that_side() {
    use lapce_app::{focus_target::FocusTarget, window_tab::Focus};
    let mut lapce = Lapce::start(repository(true));
    open_a_diff_editor(&mut lapce);
    let sides = read_first_tab(&lapce, |tab| {
        use floem::reactive::SignalWith;
        tab.main_split.diff_editors.with_untracked(|diffs| {
            let diff = diffs.values().next().expect("a diff editor");
            (diff.left.id(), diff.right.id())
        })
    });
    let focus_right = |lapce: &Lapce| {
        read_first_tab(lapce, |tab| {
            use floem::reactive::{SignalGet, SignalWith};
            tab.main_split.diff_editors.with_untracked(|diffs| {
                diffs.values().next().unwrap().focus_right.get_untracked()
            })
        })
    };
    lapce.focus_editor();
    for (side, right) in [(sides.1, true), (sides.0, false)] {
        assert_floem_move_sets(
            &mut lapce,
            &format!("a move into the diff side, right {right}"),
            move |_| FocusTarget::Editor(side),
            Focus::Workbench,
        );
        assert_eq!(focus_right(&lapce), right, "the diff editor's focused side");
    }
}

fn a_plugin_off_for_a_workspace_is_off_there_alone_after_a_restart() {
    let volt = |name: &str| lapce_rpc::plugin::VoltInfo {
        name: name.to_string(),
        version: "0.1.0".to_string(),
        display_name: name.to_string(),
        author: "test".to_string(),
        description: String::new(),
        repository: None,
        wasm: true,
        updated_at_ts: 0,
    };
    // The names of the plugins that are off everywhere, and in this workspace.
    let off = |lapce: &Lapce| {
        read_first_tab(lapce, |tab| {
            use floem::reactive::SignalGet;
            let plugin = &tab.plugin;
            [plugin.disabled, plugin.workspace_disabled].map(|off| {
                off.get_untracked()
                    .into_iter()
                    .map(|id| id.name)
                    .collect::<Vec<_>>()
            })
        })
    };
    let (everywhere, here) = (volt("everywhere"), volt("here"));
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    let turned_off = here.clone();
    with_first_tab(&mut lapce, move |tab| {
        tab.plugin.disable_volt(everywhere);
        tab.plugin.disable_volt_for_ws(turned_off);
    });
    let mut lapce = restart(lapce);
    assert_eq!(off(&lapce), [vec!["everywhere"], vec!["here"]]);
    with_first_tab(&mut lapce, move |tab| tab.plugin.enable_volt_for_ws(here));
    let lapce = restart(lapce);
    assert_eq!(off(&lapce), [vec!["everywhere"], vec![]]);
}

/// The names that servers have marked a.txt with: by errors, an inlay hint, a code lens and a
/// symbol. Then whether it has semantic colours, and what is being worked on.
type Marks = (Vec<String>, [Option<String>; 3], bool, Vec<String>);

fn marks(tab: &lapce_app::window_tab::WindowTabData) -> Marks {
    use floem::reactive::SignalGet;
    let docs = tab.main_split.docs.get_untracked();
    let (_, doc) = docs
        .iter()
        .find(|(path, _)| path.ends_with("a.txt"))
        .unwrap();
    let errors = doc.diagnostics().diagnostics.get_untracked();
    let hints = doc.inlay_hints.get_untracked();
    let hint = hints.and_then(|hints| {
        hints.iter().next().map(|(_, hint)| match &hint.label {
            lsp_types::InlayHintLabel::String(label) => label.clone(),
            label => panic!("{label:?}"),
        })
    });
    let lenses = doc.code_lens.get_untracked();
    let lens = lenses.values().next().map(|(_, _, lenses)| {
        let names = lenses.iter().map(|lens| lens.command.as_ref().unwrap());
        names.map(|command| command.title.as_str()).collect()
    });
    let symbols = doc.document_symbol_data.get_untracked();
    let symbol = symbols.map(|symbols| {
        symbols.file.get_untracked().children[0]
            .get_untracked()
            .name
    });
    let progresses = tab.progresses.get_untracked();
    let mut errors: Vec<_> = errors
        .iter()
        .map(|error| error.diagnostic.message.clone())
        .collect();
    errors.sort();
    (
        errors,
        [hint, lens, symbol],
        !doc.line_style(0).is_empty(),
        progresses
            .values()
            .map(|progress| progress.title.clone())
            .collect(),
    )
}

/// Opens a.txt with two servers, `one`'s and another that marks it "two", and waits until both
/// have marked it. After `end` only the marks of "two" are left.
fn what_one_server_gave_goes(
    one: crate::language_server::Script,
    end: impl FnOnce(&mut Lapce),
) {
    use crate::language_server::Script;
    let names = |names: &[&str]| -> Vec<String> {
        names.iter().map(|name| name.to_string()).collect()
    };
    let mut lapce = Lapce::start(
        Fixture::new()
            .file("a.txt", "alpha\n")
            .language_server(one)
            .language_server_named("other", Script::new().marks("two")),
    );
    open_confirmed(&mut lapce, "a.txt");
    let both = names(&["one", "two"]);
    wait_for_marks(&lapce, |(errors, marks, colours, progress)| {
        let mut progress = progress.clone();
        progress.sort();
        *errors == both
            && marks.iter().all(Option::is_some)
            && *colours
            && progress == both
    });
    end(&mut lapce);
    let two = names(&["two"]);
    let all = [(); 3].map(|()| Some("two".to_string()));
    wait_for_marks(&lapce, |marks| {
        *marks == (two.clone(), all.clone(), true, two.clone())
    });
    // The last one's go too, with no server left to ask.
    turn_off(&mut lapce, "other");
    wait_for_marks(&lapce, |marks| {
        *marks == (vec![], [None, None, None], false, vec![])
    });
}

fn wait_for_marks(lapce: &Lapce, is_as_it_should_be: impl Fn(&Marks) -> bool) {
    let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
    loop {
        let marks = read_first_tab(lapce, marks);
        if is_as_it_should_be(&marks) {
            return;
        }
        assert!(std::time::Instant::now() < end, "{marks:?}");
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

fn turn_off(lapce: &mut Lapce, name: &str) {
    let volt = lapce_rpc::plugin::VoltInfo {
        name: name.to_string(),
        version: "0.1.0".to_string(),
        display_name: name.to_string(),
        author: "test".to_string(),
        description: String::new(),
        repository: None,
        wasm: true,
        updated_at_ts: 0,
    };
    with_first_tab(lapce, move |tab| tab.plugin.disable_volt(volt));
}

fn what_a_server_gave_goes_when_its_plugin_is_turned_off() {
    let one = crate::language_server::Script::new().marks("one");
    what_one_server_gave_goes(one, |lapce| {
        turn_off(lapce, "scripted-language-server")
    });
}

fn what_a_server_gave_goes_when_it_dies() {
    let one = crate::language_server::Script::new().marks("one");
    what_one_server_gave_goes(one.exit_on_signal(), |lapce| {
        lapce.fixture.signal_server()
    });
}

fn what_a_server_gives_comes_back_when_its_plugin_is_reloaded() {
    let fixture = Fixture::new()
        .file("a.txt", "alpha\n")
        .language_server(crate::language_server::Script::new().marks("one"));
    let mut lapce = Lapce::start(fixture);
    open_confirmed(&mut lapce, "a.txt");
    let one = Some("one".to_string());
    let name = || vec!["one".to_string()];
    let all = (name(), [one.clone(), one.clone(), one], true, name());
    wait_for_marks(&lapce, |marks| *marks == all);
    with_first_tab(&mut lapce, |tab| {
        use floem::reactive::SignalGet;
        let installed = tab.plugin.installed.get_untracked();
        tab.plugin.reload_volt(installed[0].meta.get_untracked());
    });
    let fixture = lapce.fixture.clone();
    lapce.wait_until("the server runs again", move || {
        let received = fixture.server_received();
        let runs = received.iter().filter(|m| m["method"] == "initialized");
        runs.count() == 2
    });
    wait_for_marks(&lapce, |marks| *marks == all);
}

fn floem_focus_moved_into_find_or_replace_gives_find_focus() {
    use lapce_app::{
        focus_target::FocusTarget, panel::kind::PanelKind, window_tab::Focus,
    };
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    editor_on_a_txt(&mut lapce);
    lapce.press_command_key("f", &[]);
    lapce.settle();
    lapce.click_node("Button \"Toggle Replace\"");
    lapce.settle();
    let editor = read_first_tab(&lapce, |tab| {
        use floem::reactive::SignalGet;
        tab.main_split
            .active_editor
            .get_untracked()
            .expect("an editor")
            .id()
    });
    let find_state = |lapce: &Lapce| {
        read_first_tab(lapce, |tab| {
            use floem::reactive::SignalGet;
            let editor = tab.main_split.active_editor.get_untracked().unwrap();
            (
                editor.find_focus.get_untracked(),
                tab.common.find.replace_focus.get_untracked(),
            )
        })
    };
    lapce.run_command("Toggle Terminal Focus");
    assert_eq!(lapce_focus(&lapce), Focus::Panel(PanelKind::Terminal));
    assert_floem_move_sets(
        &mut lapce,
        "a move into the find input",
        move |_| FocusTarget::Find(editor),
        Focus::Workbench,
    );
    assert_eq!(find_state(&lapce), (true, false), "find focus, not replace");
    assert_floem_move_sets(
        &mut lapce,
        "a move into the replace input",
        move |_| FocusTarget::Replace(editor),
        Focus::Workbench,
    );
    assert_eq!(find_state(&lapce), (true, true), "replace focus");
    assert_floem_move_sets(
        &mut lapce,
        "a move into the editor",
        move |_| FocusTarget::Editor(editor),
        Focus::Workbench,
    );
    assert_eq!(find_state(&lapce).0, false, "find focus off");
}

fn floem_focus_moved_into_a_popup_sets_lapces_focus_to_it() {
    use lapce_app::{
        code_action::CodeActionStatus, focus_target::FocusTarget,
        palette::PaletteStatus, window_tab::Focus,
    };
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    editor_on_a_txt(&mut lapce);
    // Each popup is shown without Lapce's focus, which no command does, so floem's move is the
    // only thing that gives it focus.
    with_first_tab(&mut lapce, |tab| {
        use floem::reactive::SignalUpdate;
        tab.palette.status.set(PaletteStatus::Started);
    });
    assert_floem_move_sets(
        &mut lapce,
        "a move into the palette input",
        |tab| FocusTarget::Editor(tab.palette.input_editor.id()),
        Focus::Palette,
    );
    lapce.press_key("Escape", &[]);
    lapce.settle();
    with_first_tab(&mut lapce, |tab| {
        use floem::reactive::SignalUpdate;
        tab.rename.active.set(true);
    });
    assert_floem_move_sets(
        &mut lapce,
        "a move into the rename input",
        |tab| FocusTarget::Editor(tab.rename.editor.id()),
        Focus::Rename,
    );
    lapce.press_key("Escape", &[]);
    lapce.settle();
    with_first_tab(&mut lapce, |tab| {
        use floem::reactive::{SignalGet, SignalUpdate};
        tab.code_action
            .get_untracked()
            .status
            .set(CodeActionStatus::Active);
    });
    assert_floem_move_sets(
        &mut lapce,
        "a move into the code action list",
        |_| FocusTarget::CodeAction,
        Focus::CodeAction,
    );
    lapce.press_key("Escape", &[]);
    lapce.settle();
    with_first_tab(&mut lapce, |tab| {
        use floem::reactive::SignalUpdate;
        tab.about_data.visible.set(true);
    });
    assert_floem_move_sets(
        &mut lapce,
        "a move into the about popup",
        |_| FocusTarget::About,
        Focus::AboutPopup,
    );
}

fn floem_focus_moved_into_a_panel_sets_lapces_focus_to_it() {
    use lapce_app::{
        focus_target::FocusTarget, panel::kind::PanelKind, window_tab::Focus,
    };
    let mut lapce = Lapce::start(repository(true));
    lapce.wait_for("the explorer lists kept.txt", |o| {
        has_node(o, "Label value=\"kept.txt\"")
    });
    lapce.click_node("Label value=\"kept.txt\"");
    lapce.settle();
    lapce.focus_editor();
    assert_floem_move_sets(
        &mut lapce,
        "a move into the explorer",
        |_| FocusTarget::Panel(PanelKind::FileExplorer),
        Focus::Panel(PanelKind::FileExplorer),
    );
    for (switcher, kind) in [
        ("Search", PanelKind::Search),
        ("Plugins", PanelKind::Plugin),
        ("Source Control", PanelKind::SourceControl),
    ] {
        lapce.click_panel_switcher(switcher);
        lapce.settle();
        lapce.focus_editor();
        assert_floem_move_sets(
            &mut lapce,
            &format!("a move into the {switcher} panel"),
            move |_| FocusTarget::Panel(kind),
            Focus::Panel(kind),
        );
        lapce.focus_editor();
        assert_floem_move_sets(
            &mut lapce,
            &format!("a move into the {switcher} panel's input"),
            move |tab| match kind {
                PanelKind::Search => {
                    FocusTarget::Editor(tab.global_search.editor.id())
                }
                PanelKind::Plugin => FocusTarget::ExtensionSearch,
                _ => FocusTarget::CommitMessage,
            },
            Focus::Panel(kind),
        );
    }
}

/// The terminal ids of the first window tab, by terminal tab, and the active tab and terminal.
/// Headless only.
pub fn terminals(
    lapce: &Lapce,
) -> (Vec<Vec<lapce_rpc::terminal::TermId>>, usize, usize) {
    read_first_tab(lapce, |tab| {
        use floem::reactive::{SignalGet, SignalWith};
        tab.terminal.tab_info.with_untracked(|info| {
            let ids = info
                .tabs
                .iter()
                .map(|(_, tab)| {
                    tab.terminals.with_untracked(|terminals| {
                        terminals.iter().map(|(_, t)| t.term_id).collect()
                    })
                })
                .collect();
            let active = info
                .tabs
                .get(info.active)
                .map(|(_, tab)| tab.active.get_untracked());
            (ids, info.active, active.unwrap_or(usize::MAX))
        })
    })
}

fn floem_focus_moved_into_a_terminal_makes_it_the_active_one() {
    use lapce_app::{
        focus_target::FocusTarget, panel::kind::PanelKind, window_tab::Focus,
    };
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    editor_on_a_txt(&mut lapce);
    lapce.run_command("Create New Terminal Tab");
    let (ids, active_tab, _) = terminals(&lapce);
    assert_eq!(ids.len(), 2, "two terminal tabs");
    lapce.focus_editor();
    let shown = ids[active_tab][0];
    assert_floem_move_sets(
        &mut lapce,
        "a move into the second terminal tab",
        move |_| FocusTarget::Terminal(shown),
        Focus::Panel(PanelKind::Terminal),
    );
    assert_eq!(
        terminals(&lapce).1,
        active_tab,
        "the terminal's tab is active"
    );
    with_first_tab(&mut lapce, move |tab| tab.terminal.split(shown));
    let (ids, _, active) = terminals(&lapce);
    assert_eq!(ids[active_tab].len(), 2, "a split terminal");
    assert_eq!(active, 0, "the first terminal is active after the split");
    let second = ids[active_tab][1];
    assert_floem_move_sets(
        &mut lapce,
        "a move into the split's second terminal",
        move |_| FocusTarget::Terminal(second),
        Focus::Panel(PanelKind::Terminal),
    );
    assert_eq!(terminals(&lapce).2, 1, "the second terminal is active");
    assert_floem_move_sets(
        &mut lapce,
        "a move back into the first terminal",
        move |_| FocusTarget::Terminal(shown),
        Focus::Panel(PanelKind::Terminal),
    );
    assert_eq!(terminals(&lapce).2, 0, "the first terminal is active");
}

fn a_floem_focus_move_into_the_problem_panel_leaves_lapces_focus() {
    use lapce_app::{
        focus_target::FocusTarget, panel::kind::PanelKind, window_tab::Focus,
    };
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    editor_on_a_txt(&mut lapce);
    lapce.click_panel_switcher("Problems");
    lapce.settle();
    lapce.focus_editor();
    let editor = focused_id(&mut lapce);
    request_focus_on(&mut lapce, |_| FocusTarget::Panel(PanelKind::Problem));
    assert_eq!(lapce_focus(&lapce), Focus::Workbench, "Lapce's focus");
    assert_eq!(
        focused_id(&mut lapce),
        editor,
        "the editor is focused again"
    );
    lapce.focus_terminal();
    assert_eq!(
        lapce_focus(&lapce),
        Focus::Workbench,
        "after a click in the problem panel"
    );
    lapce.run_command("Toggle Terminal Focus");
    assert_eq!(
        lapce_focus(&lapce),
        Focus::Panel(PanelKind::Terminal),
        "a palette command that moves focus"
    );
}

fn a_floem_focus_move_while_the_alert_shows_leaves_lapces_focus() {
    use lapce_app::{
        focus_target::FocusTarget, panel::kind::PanelKind, window_tab::Focus,
    };
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    editor_on_a_txt(&mut lapce);
    lapce.type_keys("x");
    lapce.settle();
    lapce.press_command_key("w", &[]);
    lapce.settle();
    let alert = "AlertDialog \"Do you want to save the changes you made to a.txt?\"";
    assert_focused(&mut lapce, alert, "closing a changed file");
    request_focus_on(&mut lapce, |_| FocusTarget::Panel(PanelKind::FileExplorer));
    assert_eq!(lapce_focus(&lapce), Focus::Workbench, "Lapce's focus");
    assert_focused(&mut lapce, alert, "a move into the explorer");
}

fn a_floem_move_between_settings_inputs_after_an_unfollowed_one_is_followed() {
    use lapce_app::{
        editor_tab::EditorTabChild, panel::kind::PanelKind, window_tab::Focus,
    };
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    editor_on_a_txt(&mut lapce);
    lapce.click_panel_switcher("Search");
    lapce.settle();
    lapce.run_command("Split Vertical");
    lapce.run_command("Open Settings");
    let first = a_settings_input(&mut lapce);
    let outline = lapce.snapshot();
    let second = nodes(&outline)
        .filter(|node| node.starts_with("TextInput") && bounds(node).is_some())
        .filter_map(node_id)
        .find(|id| *id != first && in_settings(&outline, *id))
        .unwrap_or_else(|| panic!("a second settings input; outline:\n{outline}"));
    lapce.focus_editor();
    assert_eq!(lapce_focus(&lapce), Focus::Workbench);
    let view = |node: u64| {
        floem::ViewId::from_accesskit_id(floem::accesskit::NodeId(node))
            .expect("a view")
    };
    with_first_tab(&mut lapce, move |tab| {
        use floem::reactive::SignalUpdate;
        view(first).request_focus();
        tab.common.focus.set(Focus::Panel(PanelKind::Search));
    });
    assert_eq!(
        lapce_focus(&lapce),
        Focus::Panel(PanelKind::Search),
        "Lapce's write in the move's update wins"
    );
    assert_eq!(focused_id(&mut lapce), first, "the first input keeps focus");

    with_first_tab(&mut lapce, move |_| view(second).request_focus());

    assert_eq!(focused_id(&mut lapce), second, "the second input has focus");
    assert_eq!(
        lapce_focus(&lapce),
        Focus::Workbench,
        "Lapce follows the move to the second input"
    );
    assert!(
        active_tab_child(&lapce)
            .is_some_and(|(_, child)| matches!(child, EditorTabChild::Settings(_))),
        "the settings tab is active"
    );
}

/// Moves floem's focus to the view `node`'s, or to Lapce's app view with `None`, from the
/// editor, in the same update as Lapce writes its focus to the search panel, and returns the
/// focused node once settled. Headless only.
fn moved_with_a_search_write(lapce: &mut Lapce, node: Option<u64>) -> u64 {
    use lapce_app::{panel::kind::PanelKind, window_tab::Focus};
    lapce.focus_editor();
    lapce.with_app(move |app| {
        use floem::reactive::{SignalGet, SignalUpdate};
        let windows = app.windows.get_untracked();
        let window = windows.values().next().expect("a window");
        let tabs = window.window_tabs.get_untracked();
        let (_, tab) = tabs.iter().next().expect("a window tab");
        let view = match node {
            Some(node) => {
                floem::ViewId::from_accesskit_id(floem::accesskit::NodeId(node))
                    .expect("a view")
            }
            None => window.common.app_view_id.get_untracked(),
        };
        view.request_focus();
        tab.common.focus.set(Focus::Panel(PanelKind::Search));
    });
    lapce.settle();
    focused_id(lapce)
}

fn the_pockets_are_the_plain_inputs_and_what_lies_in_no_target() {
    use lapce_app::{
        focus_target::FocusTarget, panel::kind::PanelKind, window_tab::Focus,
    };
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    editor_on_a_txt(&mut lapce);
    lapce.click_panel_switcher("Search");
    lapce.settle();
    lapce.run_command("Split Vertical");
    lapce.run_command("Open Settings");
    let input = a_settings_input(&mut lapce);
    lapce.scroll_into_view("CheckBox");
    lapce.settle();
    // Twice, so modal editing ends as it started.
    for _ in 0..2 {
        lapce.click_node("CheckBox");
        lapce.settle();
    }
    let checkbox = focused_id(&mut lapce);
    let settings = node_id(
        find_node(&lapce.snapshot(), "Group \"Settings\"")
            .expect("the settings tab"),
    )
    .unwrap();
    let search = read_first_tab(&lapce, |tab| {
        tab.common
            .focus_targets
            .view(&FocusTarget::Panel(PanelKind::Search))
            .expect("the search panel is shown")
            .accesskit_id()
            .0
    });

    assert_eq!(
        moved_with_a_search_write(&mut lapce, Some(input)),
        input,
        "a settings input is a pocket"
    );
    for (what, node) in [
        ("a checkbox", Some(checkbox)),
        ("the settings tab's own view", Some(settings)),
        ("the app view", None),
    ] {
        let landed = moved_with_a_search_write(&mut lapce, node);
        let outline = lapce.snapshot();
        assert!(
            landed == search
                || subtree(&outline, &node_by_id(&outline, search)).is_some_and(
                    |under| under.iter().any(|n| node_id(n) == Some(landed))
                ),
            "{what} is not a pocket: floem's focus goes to the search panel, not {}; outline:\n{outline}",
            node_by_id(&outline, landed)
        );
        assert_eq!(lapce_focus(&lapce), Focus::Panel(PanelKind::Search));
    }
}

fn an_open_settings_list_outside_every_target_keeps_floems_focus() {
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    editor_on_a_txt(&mut lapce);
    lapce.run_command("Open Settings");
    let current = "Label value=\"Lapce Dark\"";
    lapce.scroll_into_view(current);
    lapce.settle();
    lapce.click_node(current);
    lapce.settle();
    lapce.wait_for("the colour theme list shows Lapce Light", |outline| {
        has_node(outline, "Label value=\"Lapce Light\"")
    });
    let list = focused_id(&mut lapce);
    lapce.settle();
    let outline = lapce.snapshot();
    assert!(
        !in_settings(&outline, list) && focused_id(&mut lapce) == list,
        "the open list outside every target keeps floem's focus; outline:\n{outline}"
    );
}

/// Keeps Lapce from settling until the returned guard drops. Headless only.
fn keep_busy(lapce: &Lapce) -> floem::settle::PendingGuard {
    lapce.with_app(|_| {
        floem::settle::PendingWork::current().guard("a test keeping Lapce busy")
    })
}

/// A panic a test caught: its message and the file it names.
struct Panicked {
    message: String,
    file: String,
}

/// The panic `run` ends in, or `None` when it returns.
fn panic_of(run: impl FnOnce()) -> Option<Panicked> {
    let file = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
    let previous = std::panic::take_hook();
    {
        let file = file.clone();
        std::panic::set_hook(Box::new(move |info| {
            if let Some(location) = info.location() {
                *file.lock().unwrap() = location.file().to_string();
            }
        }));
    }
    let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(run));
    std::panic::set_hook(previous);
    let panicked = caught.err()?;
    let message = panicked
        .downcast_ref::<String>()
        .cloned()
        .or_else(|| panicked.downcast_ref::<&str>().map(|s| s.to_string()))
        .unwrap_or_default();
    let file = file.lock().unwrap().clone();
    Some(Panicked { message, file })
}

fn a_wait_judges_no_moment_while_lapce_is_busy() {
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    lapce.settle();
    let busy = keep_busy(&lapce);
    let judged = Arc::new(AtomicUsize::new(0));
    let failure = panic_of(|| {
        let judged = judged.clone();
        lapce.wait_for_within(
            std::time::Duration::from_secs(3),
            "any outline",
            move |_| {
                judged.fetch_add(1, Ordering::SeqCst);
                true
            },
        );
    });
    drop(busy);
    assert_eq!(
        judged.load(Ordering::SeqCst),
        0,
        "no outline is judged while Lapce is busy"
    );
    let failure = failure.expect("the wait fails at its bound").message;
    assert!(
        failure.contains("did not settle"),
        "the failure says Lapce did not settle: {failure}"
    );
}

fn never_judges_only_settled_moments() {
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    lapce.settle();
    let held = Arc::new(AtomicBool::new(true));
    let busy = keep_busy(&lapce);
    let release = {
        let held = held.clone();
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(1500));
            held.store(false, Ordering::SeqCst);
            drop(busy);
        })
    };
    let wrong = held.clone();
    lapce.never(
        std::time::Duration::from_secs(3),
        "a moment while Lapce was busy was judged",
        move || wrong.load(Ordering::SeqCst),
    );
    release.join().unwrap();

    let busy = keep_busy(&lapce);
    let failure = panic_of(|| {
        lapce.never(std::time::Duration::from_secs(2), "never true", || false)
    });
    drop(busy);
    let failure = failure
        .expect("a period with no settled moment fails")
        .message;
    assert!(
        failure.contains("did not settle"),
        "the failure says Lapce did not settle: {failure}"
    );
}

fn never_fails_on_a_settled_moment_where_wrong_holds() {
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    lapce.settle();
    let failure = panic_of(|| {
        lapce.never(
            std::time::Duration::from_secs(2),
            "the wrong thing held",
            || true,
        )
    })
    .expect("never fails when wrong holds on a settled moment");
    assert!(
        failure.message.contains("the wrong thing held"),
        "the failure names what held: {}",
        failure.message
    );
    assert!(
        failure.file.ends_with("tests.rs"),
        "the failure points at the test, not at {}",
        failure.file
    );
}

fn an_explorer_rename_from_the_palette_ends_with_focus_in_the_explorer() {
    use lapce_app::{panel::kind::PanelKind, window_tab::Focus};
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    editor_on_a_txt(&mut lapce);
    lapce.run_command("Rename File");
    assert_focused(&mut lapce, "TextInput \"Rename\"", "starting the rename");
    assert_eq!(
        lapce_focus(&lapce),
        Focus::Workbench,
        "Lapce's focus while naming: the palette's close wrote it in the update the naming box took focus"
    );
    lapce.type_keys("z");
    lapce.press_key("Enter", &[]);
    lapce.settle();
    assert!(!naming(&lapce), "Enter ends the rename");
    assert_eq!(
        lapce_focus(&lapce),
        Focus::Panel(PanelKind::FileExplorer),
        "Lapce's focus after the rename"
    );
    assert_focused(&mut lapce, "Group \"File Explorer\"", "ending the rename");
    let workspace = lapce.fixture.workspace().to_path_buf();
    lapce.wait_until("the file is renamed", || {
        !workspace.join("a.txt").exists() && workspace.join("z.txt").exists()
    });
}

fn headless() -> bool {
    crate::driver::Backend::from_env() == crate::driver::Backend::Headless
}

/// Opens the palette and closes it with Escape.
fn palette_opened_and_escaped(lapce: &mut Lapce) {
    lapce.press_command_key("p", &["shift"]);
    lapce.settle();
    assert_focused(lapce, "TextInput", "opening the palette");
    lapce.press_key("Escape", &[]);
    lapce.settle();
}

fn escaping_the_palette_returns_focus_to_the_terminal() {
    use lapce_app::{panel::kind::PanelKind, window_tab::Focus};
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    editor_on_a_txt(&mut lapce);
    lapce.focus_terminal();
    assert_focused(
        &mut lapce,
        "Terminal \"Terminal\"",
        "a click in the terminal",
    );
    palette_opened_and_escaped(&mut lapce);
    assert_focused(&mut lapce, "Terminal \"Terminal\"", "escaping the palette");
    if headless() {
        assert_eq!(lapce_focus(&lapce), Focus::Panel(PanelKind::Terminal));
    }
}

fn escaping_the_palette_returns_focus_to_a_search_or_settings_input_or_the_editor() {
    use lapce_app::{panel::kind::PanelKind, window_tab::Focus};
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    editor_on_a_txt(&mut lapce);
    palette_opened_and_escaped(&mut lapce);
    assert_focused(&mut lapce, "MultilineTextInput", "escaping over the editor");
    if headless() {
        assert_eq!(lapce_focus(&lapce), Focus::Workbench);
    }
    lapce.click_panel_switcher("Search");
    lapce.settle();
    lapce.click_node("TextInput \"Search\"");
    lapce.settle();
    assert_focused(&mut lapce, "TextInput \"Search\"", "a click in search");
    palette_opened_and_escaped(&mut lapce);
    assert_focused(&mut lapce, "TextInput \"Search\"", "escaping over search");
    if headless() {
        assert_eq!(lapce_focus(&lapce), Focus::Panel(PanelKind::Search));
    }
    lapce.run_command("Open Settings");
    let outline = lapce.snapshot();
    let input = nodes(&outline)
        .find(|node| {
            node.starts_with("TextInput")
                && bounds(node).is_some_and(|b| b.0 > 300.0)
        })
        .and_then(node_id)
        .unwrap_or_else(|| panic!("a settings input; outline:\n{outline}"));
    lapce.click(input);
    lapce.settle();
    assert_eq!(focused_id(&mut lapce), input, "a click in a settings input");
    palette_opened_and_escaped(&mut lapce);
    assert_eq!(
        focused_id(&mut lapce),
        input,
        "escaping over a settings input"
    );
    if headless() {
        assert_eq!(lapce_focus(&lapce), Focus::Workbench);
    }
}

fn palette_commands_that_move_focus_end_where_they_put_it() {
    use lapce_app::{
        editor_tab::EditorTabChild, panel::kind::PanelKind, window_tab::Focus,
    };
    let mut lapce = Lapce::start(
        Fixture::new()
            .file("a.txt", "alpha\n")
            .file("b.txt", "beta\n"),
    );
    editor_on_a_txt(&mut lapce);
    lapce.run_command("Toggle Terminal Focus");
    assert_focused(&mut lapce, "Terminal \"Terminal\"", "Toggle Terminal Focus");
    if headless() {
        assert_eq!(lapce_focus(&lapce), Focus::Panel(PanelKind::Terminal));
    }

    let before = if headless() {
        active_tab_child(&lapce).map(|(id, _)| id)
    } else {
        None
    };
    lapce.run_command("Split Vertical");
    assert_focused(
        &mut lapce,
        "MultilineTextInput",
        "Split Vertical over the terminal",
    );
    if headless() {
        assert_eq!(
            lapce_focus(&lapce),
            Focus::Workbench,
            "after Split Vertical"
        );
        let after = active_tab_child(&lapce).map(|(id, _)| id);
        assert_eq!(after, before, "Split Vertical leaves its tab active");
    }

    lapce.focus_terminal();
    lapce.run_command("Open Settings");
    let outline = lapce.snapshot();
    let in_settings = focused(&outline).is_some_and(|node| {
        node.starts_with("Group \"Settings\"")
            || subtree(&outline, "Group \"Settings\"")
                .is_some_and(|under| under.contains(&node))
    });
    assert!(
        in_settings,
        "Open Settings over the terminal ends in settings; outline:\n{outline}"
    );
    if headless() {
        assert_eq!(lapce_focus(&lapce), Focus::Workbench, "after Open Settings");
    }

    lapce.focus_terminal();
    lapce.press_command_key("p", &["shift"]);
    lapce.settle();
    // Without the command palette's ":" prefix, the palette searches files.
    lapce.press_key("Backspace", &[]);
    lapce.type_keys("b.txt");
    lapce.wait_for("the palette lists b.txt", |outline| {
        nodes(outline).any(|node| node.starts_with("ListBoxOption \"b.txt"))
    });
    lapce.press_key("Enter", &[]);
    lapce.settle();
    let outline = lapce.snapshot();
    assert!(
        focused(&outline)
            .is_some_and(|node| node.starts_with("MultilineTextInput value=\"beta")),
        "a file opened from the palette over the terminal is focused; outline:\n{outline}"
    );
    if headless() {
        assert_eq!(lapce_focus(&lapce), Focus::Workbench, "after opening b.txt");
        assert!(
            matches!(
                active_tab_child(&lapce),
                Some((_, EditorTabChild::Editor(_)))
            ),
            "an editor is the active child"
        );
    }
}

fn the_code_action_list_returns_focus_on_escape_and_keeps_a_click_elsewhere() {
    use lapce_app::{
        code_action::CodeActionStatus, panel::kind::PanelKind, window_tab::Focus,
    };
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    editor_on_a_txt(&mut lapce);
    let editor = focused_id(&mut lapce);
    let open = |lapce: &mut Lapce| {
        with_first_tab(lapce, |tab| {
            use floem::reactive::{SignalGet, SignalUpdate};
            tab.code_action
                .get_untracked()
                .status
                .set(CodeActionStatus::Active);
            tab.common.focus.set(Focus::CodeAction);
        });
        assert_focused(lapce, "ListBox \"Code Actions\"", "opening code actions");
    };
    open(&mut lapce);
    lapce.press_key("Escape", &[]);
    lapce.settle();
    assert_eq!(focused_id(&mut lapce), editor, "the editor after Escape");
    assert_eq!(lapce_focus(&lapce), Focus::Workbench, "after Escape");
    open(&mut lapce);
    lapce.focus_terminal();
    assert_focused(
        &mut lapce,
        "Terminal \"Terminal\"",
        "a click in the terminal",
    );
    assert_eq!(
        lapce_focus(&lapce),
        Focus::Panel(PanelKind::Terminal),
        "a click in the terminal with the list open"
    );
}

fn rename_returns_focus_to_its_editor_on_escape_and_enter() {
    use lapce_app::window_tab::Focus;
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    editor_on_a_txt(&mut lapce);
    let editor = focused_id(&mut lapce);
    for key in ["Escape", "Enter"] {
        with_first_tab(&mut lapce, |tab| {
            use floem::reactive::SignalUpdate;
            tab.rename.active.set(true);
            tab.common.focus.set(Focus::Rename);
        });
        assert_focused(&mut lapce, "TextInput \"Rename\"", "showing rename");
        lapce.press_key(key, &[]);
        lapce.settle();
        assert_eq!(focused_id(&mut lapce), editor, "the editor after {key}");
        assert_eq!(lapce_focus(&lapce), Focus::Workbench, "after {key}");
    }
}

fn accepting_a_palette_command_keeps_its_focus_as_before() {
    use lapce_app::window_tab::Focus;
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    editor_on_a_txt(&mut lapce);
    let (x, y, _, _) = lapce.node_bounds("MultilineTextInput");
    lapce.click_at(x + 15.0, y + 8.0);
    lapce.settle();
    lapce.run_command("Toggle Search Focus");
    lapce.settle();
    let text = tab_editor_text(&lapce, |tab| tab.global_search.editor.clone());
    assert_eq!(
        text, "alpha",
        "the search prefilled with the word at the cursor"
    );
    lapce.focus_terminal();
    lapce.run_command("Toggle Inlay Hints");
    assert_eq!(
        lapce_focus(&lapce),
        Focus::Workbench,
        "a command that moves no focus"
    );
}

fn the_about_popup_returns_focus_to_the_terminal_or_leaves_the_workbench() {
    use lapce_app::{panel::kind::PanelKind, window_tab::Focus};
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    editor_on_a_txt(&mut lapce);
    lapce.focus_terminal();
    lapce.run_command("About Lapce");
    assert_focused(&mut lapce, "Dialog \"About Lapce\"", "opening about");
    lapce.press_key("Escape", &[]);
    lapce.settle();
    assert_focused(&mut lapce, "Terminal \"Terminal\"", "escaping about");
    assert_eq!(lapce_focus(&lapce), Focus::Panel(PanelKind::Terminal));
    lapce.run_command("About Lapce");
    assert_focused(&mut lapce, "Dialog \"About Lapce\"", "opening about again");
    lapce.click_at(20.0, 300.0);
    lapce.settle();
    assert_eq!(
        lapce_focus(&lapce),
        Focus::Workbench,
        "a click on the backdrop"
    );
}

fn an_alert_from_the_palette_returns_focus_to_the_editor() {
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    editor_on_a_txt(&mut lapce);
    let editor = focused_id(&mut lapce);
    lapce.type_keys("x");
    lapce.settle();
    lapce.run_command("Split Close");
    assert_focused(
        &mut lapce,
        "AlertDialog \"Do you want to save the changes you made to a.txt?\"",
        "Split Close on a changed file",
    );
    lapce.click_node("Label value=\"Cancel\"");
    lapce.settle();
    assert_eq!(focused_id(&mut lapce), editor, "the editor after Cancel");
}

fn closing_the_only_editor_from_the_palette_leaves_the_workbench() {
    use lapce_app::window_tab::Focus;
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    editor_on_a_txt(&mut lapce);
    lapce.run_command("Split Close");
    assert_eq!(lapce_focus(&lapce), Focus::Workbench, "Lapce's focus");
    let outline = lapce.snapshot();
    assert!(
        focused(&outline).is_some_and(|node| node.starts_with("GenericContainer")
            && node.ends_with("@0,0 800x600")),
        "the window's root view is focused with no editor; outline:\n{outline}"
    );
}

/// The editor font size input in Settings, scrolled into view, by id.
fn a_settings_input(lapce: &mut Lapce) -> u64 {
    let input = "TextInput value=\"13\"";
    lapce.scroll_into_view(input);
    lapce.settle();
    let outline = lapce.snapshot();
    find_node(&outline, input)
        .and_then(node_id)
        .unwrap_or_else(|| panic!("the font size input; outline:\n{outline}"))
}

/// Whether the node with `id` is in the Settings tab or is it.
fn in_settings(outline: &str, id: u64) -> bool {
    nodes(outline).any(|node| {
        node_id(node) == Some(id) && node.starts_with("Group \"Settings\"")
    }) || subtree(outline, "Group \"Settings\"")
        .is_some_and(|under| under.iter().any(|node| node_id(node) == Some(id)))
}

/// A node's value, as its outline line shows it.
fn value_of(node: &str) -> Option<String> {
    let start = node.find(" value=\"")? + " value=\"".len();
    let end = node[start..].find("\" ")? + start;
    Some(node[start..end].to_string())
}

/// The node with `id` in `outline`.
fn node_by_id(outline: &str, id: u64) -> String {
    nodes(outline)
        .find(|node| node_id(node) == Some(id))
        .unwrap_or_else(|| panic!("node #{id}; outline:\n{outline}"))
        .to_string()
}

/// The window's pixels. Headless only.
pub struct Screenshot {
    width: usize,
    height: usize,
    channels: usize,
    data: Vec<u8>,
}

impl Screenshot {
    pub fn take(lapce: &mut Lapce) -> Screenshot {
        let path = lapce.fixture.profile().join("screenshot.png");
        lapce.save_screenshot(&path);
        let decoder = png::Decoder::new(std::fs::File::open(&path).unwrap());
        let mut reader = decoder.read_info().unwrap();
        let mut data = vec![0; reader.output_buffer_size()];
        let info = reader.next_frame(&mut data).unwrap();
        Screenshot {
            width: info.width as usize,
            height: info.height as usize,
            channels: info.color_type.samples(),
            data,
        }
    }

    /// The pixel at `x`, `y`, rounded, or `None` outside the window.
    pub fn at(&self, x: f64, y: f64) -> Option<[u8; 3]> {
        let (x, y) = (x.round() as usize, y.round() as usize);
        if x >= self.width || y >= self.height {
            return None;
        }
        let i = (y * self.width + x) * self.channels;
        Some([self.data[i], self.data[i + 1], self.data[i + 2]])
    }
}

/// Whether the theme's `editor.focus` colour is drawn just outside at least two edges of the
/// node's bounds, as the focus ring is. Headless only, for the colour.
pub fn ring_shown(lapce: &mut Lapce, id: u64) -> bool {
    use floem::reactive::SignalGet;
    lapce.scroll_node_into_view(id);
    lapce.settle();
    let outline = lapce.snapshot();
    let (x, y, w, h) = bounds(&node_by_id(&outline, id)).expect("bounds");
    let colour = read_first_tab(lapce, |tab| {
        let config = tab.common.config.get_untracked();
        let c = config
            .color(lapce_app::config::color::LapceColor::EDITOR_FOCUS)
            .to_rgba8();
        [c.r, c.g, c.b]
    });
    let image = Screenshot::take(lapce);
    let at = |x: f64, y: f64| image.at(x, y);
    let near = |p: [u8; 3]| {
        p.iter()
            .zip(colour)
            .all(|(a, b)| (*a as i32 - b as i32).abs() <= 24)
    };
    let mid_y = y + h / 2.0;
    let mid_x = x + w / 2.0;
    let samples: Vec<_> = [
        (x - 1.5, mid_y),
        (x + w + 1.5, mid_y),
        (mid_x, y - 1.5),
        (mid_x, y + h + 1.5),
    ]
    .into_iter()
    .filter_map(|(px, py)| at(px, py))
    .collect();
    eprintln!(
        "ring check at #{id} {x},{y} {w}x{h}: editor.focus {colour:?}, outside the edges {samples:?}"
    );
    // The settings tab clips a control's bottom or right edge when it is scrolled to the end.
    samples.iter().filter(|p| near(**p)).count() >= 2
}

fn tab_moves_between_settings_controls() {
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    editor_on_a_txt(&mut lapce);
    lapce.run_command("Open Settings");
    let input = a_settings_input(&mut lapce);
    lapce.click_node("TextInput value=\"13\"");
    lapce.settle();
    assert_eq!(focused_id(&mut lapce), input, "a click in a settings input");
    let value = node_by_id(&lapce.snapshot(), input);
    lapce.press_key("Tab", &[]);
    lapce.settle();
    let next = focused_id(&mut lapce);
    let outline = lapce.snapshot();
    assert_ne!(
        next, input,
        "Tab moves focus off the input; outline:\n{outline}"
    );
    assert!(
        in_settings(&outline, next),
        "Tab moves to a settings control; outline:\n{outline}"
    );
    assert_eq!(
        value_of(&node_by_id(&outline, input)),
        value_of(&value),
        "Tab inserts nothing into the input"
    );
    if headless() {
        assert!(
            ring_shown(&mut lapce, next),
            "the control Tab focused shows the ring"
        );
    }
    lapce.press_key("Tab", &["shift"]);
    lapce.settle();
    assert_eq!(
        focused_id(&mut lapce),
        input,
        "Shift+Tab returns to the input"
    );
}

fn tab_and_enter_answer_an_alert() {
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    editor_on_a_txt(&mut lapce);
    lapce.type_keys("x");
    lapce.settle();
    lapce.press_command_key("w", &[]);
    lapce.settle();
    let alert = "AlertDialog \"Do you want to save the changes you made to a.txt?\"";
    assert_focused(&mut lapce, alert, "closing a changed file");
    let mut seen = Vec::new();
    for _ in 0..4 {
        lapce.press_key("Tab", &[]);
        lapce.settle();
        let outline = lapce.snapshot();
        let node = focused(&outline)
            .unwrap_or_else(|| panic!("a focused node; outline:\n{outline}"))
            .to_string();
        assert!(
            subtree(&outline, alert)
                .is_some_and(|under| under.contains(&node.as_str())),
            "Tab stays in the alert, not {node}; outline:\n{outline}"
        );
        seen.push(node.split(" #").next().unwrap().to_string());
    }
    for button in ["Save", "Don't Save", "Cancel"] {
        assert!(
            seen.iter()
                .any(|node| node.contains(&format!("value=\"{button}\""))),
            "Tab reaches {button}: {seen:?}"
        );
    }
    assert_eq!(seen[0], seen[3], "Tab wraps inside the alert: {seen:?}");
    while !focused(&lapce.snapshot())
        .is_some_and(|node| node.contains("value=\"Don't Save\""))
    {
        lapce.press_key("Tab", &[]);
        lapce.settle();
    }
    lapce.press_key("Enter", &[]);
    lapce.settle();
    let outline = lapce.snapshot();
    assert!(
        !has_node(&outline, alert),
        "Enter on Don't Save closes the alert; outline:\n{outline}"
    );
    assert_eq!(
        std::fs::read_to_string(lapce.fixture.workspace().join("a.txt")).unwrap(),
        "alpha\n",
        "a.txt is not saved"
    );
    assert!(
        !nodes(&outline)
            .any(|node| node.starts_with("MultilineTextInput value=\"x")
                || node.starts_with("MultilineTextInput value=\"alphax")),
        "the changed editor is closed; outline:\n{outline}"
    );
}

fn the_editor_and_terminal_keep_tab_and_alt_arrows() {
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    editor_on_a_txt(&mut lapce);
    // Settings, split beside the editor, gives Tab and Alt+arrows somewhere to go.
    lapce.run_command("Split Vertical");
    lapce.run_command("Open Settings");
    lapce.focus_editor();
    let editor = focused_id(&mut lapce);
    lapce.press_key("Tab", &[]);
    lapce.settle();
    assert_eq!(
        focused_id(&mut lapce),
        editor,
        "Tab keeps focus in the editor"
    );
    let value = node_by_id(&lapce.snapshot(), editor);
    assert!(
        value.contains("value=\"alpha\\n\\t") || value.contains("value=\"alpha\\n "),
        "Tab inserts in the editor: {value}"
    );
    for key in ["ArrowLeft", "ArrowRight", "ArrowUp", "ArrowDown"] {
        lapce.press_key(key, &["alt"]);
        lapce.settle();
        assert_eq!(
            focused_id(&mut lapce),
            editor,
            "Alt+{key} keeps focus in the editor"
        );
    }
    lapce.focus_terminal();
    let terminal = focused_id(&mut lapce);
    lapce.press_key("Tab", &[]);
    lapce.settle();
    assert_eq!(
        focused_id(&mut lapce),
        terminal,
        "Tab keeps focus in the terminal"
    );
}

fn tab_writes_nothing_in_the_search_input_and_the_naming_box() {
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    editor_on_a_txt(&mut lapce);
    lapce.run_command("Rename File");
    assert_focused(&mut lapce, "TextInput \"Rename\"", "starting the rename");
    let naming_box = focused_id(&mut lapce);
    let value = node_by_id(&lapce.snapshot(), naming_box);
    for key in [&[][..], &["shift"][..]] {
        lapce.press_key("Tab", key);
        lapce.settle();
        assert_eq!(
            focused_id(&mut lapce),
            naming_box,
            "Tab {key:?} leaves focus in the naming box"
        );
        let outline = lapce.snapshot();
        assert_eq!(
            value_of(&node_by_id(&outline, naming_box)),
            value_of(&value),
            "Tab {key:?} inserts nothing into the naming box"
        );
        if headless() {
            assert!(naming(&lapce), "the rename stays open after Tab {key:?}");
        }
    }
    lapce.press_key("Escape", &[]);
    lapce.settle();
    lapce.run_command("Open Settings");
    lapce.click_panel_switcher("Search");
    lapce.settle();
    lapce.click_node("TextInput \"Search\"");
    lapce.settle();
    lapce.type_keys("al");
    lapce.settle();
    let search = focused_id(&mut lapce);
    for key in [&[][..], &["shift"][..]] {
        lapce.press_key("Tab", key);
        lapce.settle();
        let is_there = focused_id(&mut lapce) == search;
        assert_eq!(is_there, !key.is_empty(), "Tab {key:?}");
        assert_eq!(
            value_of(&node_by_id(&lapce.snapshot(), search)).as_deref(),
            Some("al"),
            "Tab {key:?} inserts nothing into the search input"
        );
    }
}

fn popups_keep_tab_inside() {
    use lapce_app::{code_action::CodeActionStatus, window_tab::Focus};
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    editor_on_a_txt(&mut lapce);
    // Settings, split beside the editor, gives Tab somewhere to go outside each popup.
    lapce.run_command("Split Vertical");
    lapce.run_command("Open Settings");
    lapce.focus_editor();
    lapce.press_command_key("p", &["shift"]);
    lapce.settle();
    let palette = focused_id(&mut lapce);
    for key in [&[][..], &["shift"][..]] {
        lapce.press_key("Tab", key);
        lapce.settle();
        assert_eq!(
            focused_id(&mut lapce),
            palette,
            "Tab {key:?} keeps the palette input"
        );
    }
    assert_eq!(
        lapce_focus(&lapce),
        Focus::Palette,
        "the palette stays open"
    );
    lapce.press_key("Escape", &[]);
    lapce.settle();
    with_first_tab(&mut lapce, |tab| {
        use floem::reactive::SignalUpdate;
        tab.rename.active.set(true);
        tab.common.focus.set(Focus::Rename);
    });
    let rename = focused_id(&mut lapce);
    lapce.press_key("Tab", &[]);
    lapce.settle();
    assert_eq!(focused_id(&mut lapce), rename, "Tab keeps the rename input");
    assert_eq!(lapce_focus(&lapce), Focus::Rename, "rename stays open");
    lapce.press_key("Escape", &[]);
    lapce.settle();
    with_first_tab(&mut lapce, |tab| {
        use floem::reactive::{SignalGet, SignalUpdate};
        tab.code_action
            .get_untracked()
            .status
            .set(CodeActionStatus::Active);
        tab.common.focus.set(Focus::CodeAction);
    });
    let list = focused_id(&mut lapce);
    lapce.press_key("Tab", &[]);
    lapce.settle();
    assert_eq!(
        focused_id(&mut lapce),
        list,
        "Tab keeps the code action list"
    );
    lapce.press_key("Escape", &[]);
    lapce.settle();
    lapce.run_command("About Lapce");
    let dialog = "Dialog \"About Lapce\"";
    let links = [
        "Website",
        "GitHub",
        "Discord",
        "Matrix",
        "Codicons (CC-BY-4.0)",
        "Octicons (MIT)",
    ];
    let mut reached = Vec::new();
    for _ in 0..2 * links.len() {
        lapce.press_key("Tab", &[]);
        lapce.settle();
        let outline = lapce.snapshot();
        let node = focused(&outline)
            .unwrap_or_else(|| panic!("focus; outline:\n{outline}"))
            .to_string();
        assert!(
            node.starts_with(dialog)
                || subtree(&outline, dialog)
                    .is_some_and(|under| under.contains(&node.as_str())),
            "Tab stays in the about popup, not {node}; outline:\n{outline}"
        );
        reached.push(node);
    }
    for (node, link) in reached.iter().zip(links.iter().cycle()) {
        assert!(
            node.starts_with(&format!("Label value=\"{link}\"")),
            "Tab walks the about links in order and wraps, expected {link}; focus went {reached:#?}"
        );
    }
}

fn tab_from_settings_never_reaches_the_root_editors_terminals_or_panels() {
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    editor_on_a_txt(&mut lapce);
    lapce.run_command("Open Settings");
    a_settings_input(&mut lapce);
    lapce.click_node("TextInput value=\"13\"");
    lapce.settle();
    let mut lapce = tab_through_settings(lapce, "Tab", &[], 30);
    // The first control in settings, so Shift+Tab crosses the wrap where the root would be.
    lapce.click_node("TextInput \"Search Settings\"");
    lapce.settle();
    tab_through_settings(lapce, "Tab", &["shift"], 3);
}

/// Presses `key` with `modifiers` `times`, asserting each lands on a settings control.
#[track_caller]
fn tab_through_settings(
    mut lapce: Lapce,
    key: &str,
    modifiers: &[&str],
    times: usize,
) -> Lapce {
    for i in 0..times {
        lapce.press_key(key, modifiers);
        lapce.settle();
        let outline = lapce.snapshot();
        let node = focused(&outline).unwrap_or_else(|| {
            panic!("focus after {modifiers:?} {key} {i}; outline:\n{outline}")
        });
        let id = node_id(node).unwrap();
        assert!(
            in_settings(&outline, id) && !node.starts_with("Group \"Settings\""),
            "{modifiers:?} {key} {i} reaches a settings control, not {node}; outline:\n{outline}"
        );
    }
    lapce
}

fn space_sets_a_checkbox_in_the_settings() {
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    editor_on_a_txt(&mut lapce);
    lapce.run_command("Open Settings");
    lapce.scroll_into_view("CheckBox");
    lapce.settle();
    let is_checked = |lapce: &mut Lapce| {
        let outline = lapce.snapshot();
        let node = nodes(&outline).find(|node| node.starts_with("CheckBox"));
        node.expect("a checkbox").contains(" checked")
    };
    lapce.click_node("CheckBox");
    lapce.settle();
    let clicked = is_checked(&mut lapce);
    for checked in [!clicked, clicked] {
        lapce.press_key("Space", &[]);
        lapce.settle();
        assert_eq!(is_checked(&mut lapce), checked);
    }
}

fn a_checkbox_in_the_settings_is_as_wide_as_its_words() {
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    resized_window_layout(&mut lapce, 1200, 900);
    lapce.run_command("Open Settings");
    lapce.scroll_into_view("CheckBox");
    lapce.settle();
    let is_checked = |lapce: &mut Lapce| {
        let outline = lapce.snapshot();
        let node = nodes(&outline).find(|node| node.starts_with("CheckBox"));
        node.expect("a checkbox").contains(" checked")
    };
    let before = is_checked(&mut lapce);
    let (x, y, w, h) =
        lapce.node_bounds("Label value=\"Enable modal editing (Vim like)\"");
    let (page_x, _, page_w, _) = lapce.node_bounds("Group \"Settings\"");
    let middle = y + h / 2.0;
    let end = x + w;
    assert!(
        page_x + page_w > end + 200.0,
        "there is room beside the words"
    );
    for beside in [end + 20.0, page_x + page_w - 40.0] {
        lapce.click_at(beside, middle);
        lapce.settle();
        assert_eq!(is_checked(&mut lapce), before, "a click at {beside}");
    }
    lapce.click_at(end - 5.0, middle);
    lapce.settle();
    assert_eq!(is_checked(&mut lapce), !before, "a click on the last word");
    let (x, y, w, h) = lapce.node_bounds("CheckBox");
    lapce.click_at(x + w / 2.0, y + h / 2.0);
    lapce.settle();
    assert_eq!(is_checked(&mut lapce), before, "a click on the box");
}

fn a_tab_has_its_close_button_at(side: &str) {
    let settings = format!("[ui]\ntab-close-button = \"{side}\"\n");
    let fixture = Fixture::new().file("a.txt", "alpha\n");
    let mut lapce = Lapce::start(fixture.settings(&settings));
    editor_on_a_txt(&mut lapce);
    let outline = lapce.snapshot();
    let tab = bounds(&node_line(&outline, "Tab \"a.txt\"")).unwrap();
    let under = subtree(&outline, "Tab \"a.txt\"").unwrap();
    let of = |start: &str| {
        let node = under.iter().find(|node| node.starts_with(start));
        bounds(node.unwrap_or_else(|| panic!("{start} in:\n{outline}"))).unwrap()
    };
    let close = of("Button \"Close\"");
    let name = of("Label value=\"a.txt\"");
    assert_eq!(
        close.0 < name.0,
        side == "Left",
        "{side}: {close:?}, {name:?}"
    );
    for (x, y, w, h) in [close, name] {
        assert!(
            x >= tab.0
                && y >= tab.1
                && x + w <= tab.0 + tab.2
                && y + h <= tab.1 + tab.3,
            "{side}: {:?} is in {tab:?}",
            (x, y, w, h)
        );
    }
    // The icon has the side that is left.
    let icon_w = tab.0 + tab.2 - (name.0 + name.2);
    let before = name.0 - tab.0;
    assert!(icon_w > 15.0 && before > 15.0, "{side}: {before}, {icon_w}");
    lapce.click_at(close.0 + close.2 / 2.0, close.1 + close.3 / 2.0);
    lapce.settle();
    let outline = lapce.snapshot();
    assert!(!has_node(&outline, "Tab \"a.txt\""), "{side}:\n{outline}");
}

fn a_keyboard_focused_checkbox_shows_the_ring_and_a_clicked_one_does_not() {
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    editor_on_a_txt(&mut lapce);
    lapce.run_command("Open Settings");
    lapce.scroll_into_view("CheckBox");
    lapce.settle();
    lapce.click_node("CheckBox");
    lapce.settle();
    let checkbox = focused_id(&mut lapce);
    let outline = lapce.snapshot();
    assert!(
        subtree(&outline, &node_by_id(&outline, checkbox)).is_some_and(|under| {
            under.iter().any(|node| node.starts_with("CheckBox"))
        }),
        "a click on a checkbox focuses it; outline:\n{outline}"
    );
    assert!(
        !ring_shown(&mut lapce, checkbox),
        "a clicked checkbox shows no ring"
    );
    lapce.press_key("Tab", &[]);
    lapce.settle();
    lapce.press_key("Tab", &["shift"]);
    lapce.settle();
    assert_eq!(
        focused_id(&mut lapce),
        checkbox,
        "Shift+Tab returns to the checkbox"
    );
    assert!(
        ring_shown(&mut lapce, checkbox),
        "a keyboard focused checkbox shows the ring"
    );
    lapce.click_node("CheckBox");
    lapce.settle();
    assert_eq!(
        focused_id(&mut lapce),
        checkbox,
        "a click on the keyboard focused checkbox keeps its focus"
    );
    assert!(
        !ring_shown(&mut lapce, checkbox),
        "a click on the keyboard focused checkbox ends its ring"
    );
}

/// Whether the explorer of the first window tab is naming a file. Headless only.
fn naming(lapce: &Lapce) -> bool {
    use lapce_rpc::file::Naming;
    lapce.with_app(|app| {
        use floem::reactive::{SignalGet, SignalWith};
        let windows = app.windows.get_untracked();
        let tabs = windows.values().next().unwrap().window_tabs.get_untracked();
        let tab = &tabs.iter().next().unwrap().1;
        tab.file_explorer
            .naming
            .with_untracked(|naming| !matches!(naming, Naming::None))
    })
}

fn the_targets_keyboard_focus_state_is_as_at_master() {
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    lapce.settle();
    lapce.click_node("Label value=\"a.txt\"");
    lapce.settle();
    lapce.focus_editor();
    let keyboard_focus = |lapce: &Lapce| {
        lapce.with_app(|app| {
            use floem::reactive::SignalGet;
            let windows = app.windows.get_untracked();
            let tabs = windows.values().next().unwrap().window_tabs.get_untracked();
            tabs.iter()
                .next()
                .unwrap()
                .1
                .common
                .keyboard_focus
                .get_untracked()
                .is_some()
        })
    };
    assert!(!keyboard_focus(&lapce), "none with the editor focused");
    lapce.press_command_key("p", &["shift"]);
    lapce.settle();
    assert!(!keyboard_focus(&lapce), "none with the palette focused");
    lapce.press_key("Escape", &[]);
    lapce.settle();
    lapce.press_command_key("f", &[]);
    lapce.settle();
    assert!(!keyboard_focus(&lapce), "none with find focused");
}

fn a_search_result_is_not_shown_in_the_place_of_another() {
    use floem::reactive::SignalWith;
    let line = ["a", "b", "c"].map(|letter| letter.repeat(300));
    let line = format!("{}needle{}beetle{}\n", line[0], line[1], line[2]);
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", &line));
    lapce.run_command("Toggle Search Focus");
    let mut picture_of = |pattern: &'static str| {
        with_first_tab(&mut lapce, move |tab| {
            tab.global_search.set_pattern(pattern.to_string())
        });
        lapce.wait_until_app("the line is found", |lapce| {
            read_first_tab(lapce, move |tab| {
                tab.global_search.search_result.with_untracked(|result| {
                    let found = result.values().next();
                    found.is_some_and(|found| {
                        found.matches.with_untracked(|found| {
                            found[0].line_content.contains(pattern)
                        })
                    }) || (pattern.is_empty() && result.is_empty())
                })
            })
        });
        lapce.settle();
        if pattern.is_empty() {
            return Vec::new();
        }
        // The explorer has one too, before it.
        let outline = lapce.snapshot();
        let file = nodes(&outline)
            .filter(|node| node.starts_with("Label value=\"a.txt\""))
            .last();
        let (x, y, _, h) = file.and_then(bounds).unwrap();
        let picture = Screenshot::take(&mut lapce);
        let rows = (0..h as usize).map(|row| y + h + row as f64);
        rows.flat_map(|y| (0..100).map(move |column| (x + column as f64, y)))
            .map(|(x, y)| picture.at(x, y))
            .collect::<Vec<_>>()
    };
    let needle = picture_of("needle");
    let in_its_place = picture_of("beetle");
    picture_of("");
    let anew = picture_of("beetle");
    assert!(needle != anew, "the two lines look alike");
    assert!(in_its_place == anew, "the line of before is shown");
}

fn typing_reaches_the_rename_global_search_and_commit_inputs() {
    use lapce_app::window_tab::Focus;
    let mut lapce = Lapce::start(repository(true));
    lapce.wait_for("the explorer lists kept.txt", |o| {
        has_node(o, "Label value=\"kept.txt\"")
    });
    lapce.run_command("Toggle Search Focus");
    lapce.type_keys("kep");
    lapce.settle();
    let text = tab_editor_text(&lapce, |tab| tab.global_search.editor.clone());
    assert_eq!(text, "kep", "the global search input");
    lapce.open_source_control();
    lapce.settle();
    let outline = lapce.snapshot();
    let (x, y, w, h) = nodes(&outline)
        .find(|node| node.starts_with("MultilineTextInput"))
        .and_then(bounds)
        .unwrap_or_else(|| panic!("the commit message editor; outline:\n{outline}"));
    lapce.click_at(x + w / 2.0, y + h / 2.0);
    lapce.settle();
    lapce.type_keys("msg");
    lapce.settle();
    assert_eq!(commit_message(&lapce), "msg", "the commit message");
    with_first_tab(&mut lapce, |tab| {
        use floem::reactive::SignalUpdate;
        tab.rename.active.set(true);
        tab.common.focus.set(Focus::Rename);
    });
    lapce.type_keys("nm");
    lapce.settle();
    let text = tab_editor_text(&lapce, |tab| tab.rename.editor.clone());
    assert_eq!(text, "nm", "the rename input");
}

/// The text of an editor of the first window tab, picked by `editor`. Headless only.
fn tab_editor_text(
    lapce: &Lapce,
    editor: impl Fn(
        &lapce_app::window_tab::WindowTabData,
    ) -> lapce_app::editor::EditorData
    + Send
    + 'static,
) -> String {
    use floem::reactive::{SignalGet, SignalWith};
    lapce.with_app(move |app| {
        let windows = app.windows.get_untracked();
        let window = windows.values().next().expect("a window");
        let tabs = window.window_tabs.get_untracked();
        let (_, tab) = tabs.iter().next().expect("a window tab");
        editor(tab)
            .doc()
            .buffer
            .with_untracked(|buffer| buffer.to_string())
    })
}

fn ime_text_reaches_the_palette_input() {
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    lapce.settle();
    lapce.press_command_key("p", &["shift"]);
    lapce.settle();
    lapce.type_text("modal");
    lapce.settle();
    let text = tab_editor_text(&lapce, |tab| tab.palette.input_editor.clone());
    assert_eq!(
        text, ":modal",
        "the palette's input, after its command prefix"
    );
    let (shown, all) = lapce.with_app(|app| {
        use floem::reactive::{SignalGet, SignalWith};
        let windows = app.windows.get_untracked();
        let tabs = windows.values().next().unwrap().window_tabs.get_untracked();
        let palette = &tabs.iter().next().unwrap().1.palette;
        (
            palette.filtered_items.with_untracked(|items| items.len()),
            palette.items.with_untracked(|items| items.len()),
        )
    });
    assert!(
        shown < all,
        "the typed text filters the items: {shown} of {all} shown"
    );
}

fn a_line_previewed_in_the_palette_leaves_its_input_method_on() {
    use floem::reactive::SignalGet;
    let fixture = Fixture::new().file("a.txt", "alpha\nbeta\n");
    let mut lapce = Lapce::start(vim(fixture));
    lapce.settle();
    lapce.click_node("Label value=\"a.txt\"");
    lapce.settle();
    lapce.focus_editor();
    lapce.settle();
    let is_on = |lapce: &Lapce| {
        read_first_tab(lapce, |tab| {
            tab.common.window_common.ime_allowed.get_untracked()
        })
    };
    assert!(!is_on(&lapce), "in vim's normal mode");
    // Ctrl+P is a motion in vim's normal mode off macOS.
    with_first_tab(&mut lapce, |tab| {
        tab.palette.run(lapce_app::palette::kind::PaletteKind::File)
    });
    lapce.settle();
    assert!(is_on(&lapce), "in the palette");
    lapce.type_text("/");
    lapce.settle();
    let previews =
        read_first_tab(&lapce, |tab| tab.palette.has_preview.get_untracked());
    assert!(previews);
    assert!(is_on(&lapce), "with a line previewed");
    lapce.press_key("Escape", &[]);
    lapce.settle();
    assert!(!is_on(&lapce), "in the editor again");
}

fn ime_text_reaches_the_find_input() {
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    lapce.settle();
    lapce.click_node("Label value=\"a.txt\"");
    lapce.settle();
    lapce.focus_editor();
    lapce.press_command_key("f", &[]);
    lapce.settle();
    lapce.type_text("alp");
    lapce.settle();
    let text = tab_editor_text(&lapce, |tab| tab.main_split.find_editor.clone());
    assert_eq!(text, "alp", "the find input");
    assert_eq!(
        lapce.document_text("a.txt").as_deref(),
        Some("alpha\n"),
        "a.txt's document"
    );
}

fn enter_and_shift_enter_in_find_move_the_caret_without_selecting() {
    use floem::reactive::{SignalGet, SignalWith};
    let mut lapce =
        Lapce::start(Fixture::new().file("a.txt", "alpha\nbeta\nalpha\n"));
    // The click lands below the text, so the caret starts after both matches.
    editor_on_a_txt(&mut lapce);
    let selected = |lapce: &Lapce| {
        read_first_tab(lapce, |tab| {
            let editor = tab.main_split.active_editor.get_untracked().unwrap();
            let text = editor.editor.rope_text();
            let selection =
                editor.cursor().with_untracked(|c| c.edit_selection(&text));
            let regions = selection.regions().iter();
            regions.map(|r| (r.start, r.end)).collect::<Vec<_>>()
        })
    };
    lapce.press_command_key("f", &[]);
    lapce.settle();
    lapce.type_text("alpha");
    lapce.settle();

    lapce.press_key("Enter", &[]);
    lapce.settle();
    assert_eq!(selected(&lapce), [(0, 0)], "Enter wraps to the first match");
    lapce.press_key("Enter", &[]);
    lapce.settle();
    assert_eq!(selected(&lapce), [(11, 11)], "Enter, at the second match");
    lapce.press_key("Enter", &["shift"]);
    lapce.settle();
    assert_eq!(
        selected(&lapce),
        [(0, 0)],
        "Shift+Enter, at the first match"
    );
}

fn an_ime_preedit_shows_in_the_editor_until_committed_or_cleared() {
    use winit::event::Ime;
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    lapce.settle();
    lapce.click_node("Label value=\"a.txt\"");
    lapce.settle();
    lapce.focus_editor();
    lapce.press_command_key("End", &[]);
    lapce.settle();
    let preedit = |lapce: &Lapce| {
        let path = lapce.fixture.workspace().join("a.txt");
        lapce.with_app(move |app| {
            use floem::reactive::{SignalGet, SignalWith};
            let windows = app.windows.get_untracked();
            let tabs = windows.values().next().unwrap().window_tabs.get_untracked();
            let docs = tabs
                .iter()
                .next()
                .unwrap()
                .1
                .main_split
                .docs
                .get_untracked();
            let doc = docs
                .iter()
                .find(|(p, _)| p.ends_with("a.txt") || **p == path)
                .map(|(_, doc)| doc.clone())
                .expect("a.txt's document");
            doc.preedit
                .preedit
                .with_untracked(|p| p.as_ref().map(|p| (p.text.clone(), p.offset)))
        })
    };

    lapce.send_ime(Ime::Preedit("你".to_string(), Some((0, 3))));
    lapce.settle();
    assert_eq!(
        preedit(&lapce),
        Some(("你".to_string(), 6)),
        "the preedit and its offset while composing"
    );
    lapce.send_ime(Ime::Commit("你".to_string()));
    lapce.settle();
    assert_eq!(preedit(&lapce), None, "the preedit after the commit");
    assert_eq!(lapce.document_text("a.txt").as_deref(), Some("alpha\n你"));

    lapce.send_ime(Ime::Preedit("x".to_string(), Some((1, 1))));
    lapce.settle();
    assert_eq!(
        preedit(&lapce),
        Some(("x".to_string(), 9)),
        "a second preedit and its offset"
    );
    lapce.send_ime(Ime::Preedit(String::new(), None));
    lapce.settle();
    assert_eq!(preedit(&lapce), None, "the preedit after an empty one");
    assert_eq!(lapce.document_text("a.txt").as_deref(), Some("alpha\n你"));
}

fn the_caret_is_behind_what_is_composed_and_the_input_methods_window_below_it() {
    use floem::reactive::SignalGet;
    use winit::event::Ime;
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\nbe\n"));
    lapce.settle();
    lapce.click_node("Label value=\"a.txt\"");
    lapce.settle();
    lapce.focus_editor();
    for key in ["ArrowUp", "ArrowUp", "ArrowRight"] {
        lapce.press_key(key, &[]);
    }
    lapce.settle();
    let look = |lapce: &Lapce| {
        with_active_editor(lapce, |editor| {
            let cursor = editor.cursor().get_untracked();
            let (offset, affinity) = (cursor.offset(), cursor.affinity());
            let (above, _) = editor.editor.points_of_offset(offset, affinity);
            let origin = editor.window_origin().get_untracked()
                - editor.viewport().get_untracked().origin().to_vec2();
            (origin + above.to_vec2(), editor.input_method_area())
        })
    };
    let (caret, area) = look(&lapce);
    let line_height =
        with_active_editor(&lapce, |editor| f64::from(editor.editor.line_height(0)));
    assert_eq!(area.origin(), caret);
    assert_eq!(area.size(), floem::kurbo::Size::new(0.0, line_height));
    let mut last = caret;
    for letters in ["n", "ni", "ni hao"] {
        let end = letters.len();
        lapce.send_ime(Ime::Preedit(letters.to_string(), Some((end, end))));
        lapce.settle();
        let (behind, area) = look(&lapce);
        assert!(behind.x > last.x + 2.0, "{letters}: {last:?} to {behind:?}");
        assert_eq!(area.origin(), caret, "{letters}");
        assert_eq!(area.y1, caret.y + line_height, "{letters}");
        assert_eq!(area.x1, behind.x, "{letters}");
        last = behind;
    }
    lapce.send_ime(Ime::Commit("你好".to_string()));
    lapce.settle();
    assert_eq!(
        lapce.document_text("a.txt").as_deref(),
        Some("a你好lpha\nbe\n")
    );
    let (caret, area) = look(&lapce);
    assert_eq!(area.origin(), caret, "after the commit");
}

fn an_ime_preedit_shows_in_the_find_and_replace_inputs() {
    use winit::event::Ime;
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    lapce.settle();
    lapce.click_node("Label value=\"a.txt\"");
    lapce.settle();
    lapce.focus_editor();
    lapce.press_command_key("f", &[]);
    lapce.settle();
    let find = |tab: &lapce_app::window_tab::WindowTabData| {
        tab.main_split.find_editor.clone()
    };
    let replace = |tab: &lapce_app::window_tab::WindowTabData| {
        tab.main_split.replace_editor.clone()
    };

    lapce.send_ime(Ime::Preedit("你".to_string(), Some((0, 3))));
    lapce.settle();
    assert_eq!(
        (
            tab_editor_preedit(&lapce, find),
            active_editor_preedit(&lapce)
        ),
        (Some(("你".to_string(), 0)), None),
        "the preedit (find input, a.txt's editor) while composing in the find input"
    );
    lapce.send_ime(Ime::Commit("你".to_string()));
    lapce.settle();
    assert_eq!(
        tab_editor_preedit(&lapce, find),
        None,
        "the find input's preedit after the commit"
    );
    assert_eq!(tab_editor_text(&lapce, find), "你", "the find input");

    lapce.with_app(|app| {
        use floem::reactive::{SignalGet, SignalUpdate};
        let windows = app.windows.get_untracked();
        let tabs = windows.values().next().unwrap().window_tabs.get_untracked();
        tabs.iter()
            .next()
            .unwrap()
            .1
            .common
            .find
            .replace_active
            .set(true);
    });
    lapce.press_key("Tab", &[]);
    lapce.settle();
    lapce.send_ime(Ime::Preedit("好".to_string(), Some((0, 3))));
    lapce.settle();
    assert_eq!(
        (
            tab_editor_preedit(&lapce, replace),
            tab_editor_preedit(&lapce, find)
        ),
        (Some(("好".to_string(), 0)), None),
        "the preedit (replace input, find input) while composing in the replace input"
    );
    lapce.send_ime(Ime::Commit("好".to_string()));
    lapce.settle();
    assert_eq!(
        tab_editor_preedit(&lapce, replace),
        None,
        "the replace input's preedit after the commit"
    );
    assert_eq!(tab_editor_text(&lapce, replace), "好", "the replace input");
    assert_eq!(
        lapce.document_text("a.txt").as_deref(),
        Some("alpha\n"),
        "a.txt's document"
    );
}

/// The preedit of the editor `editor` picks from the first window tab, with its offset.
fn tab_editor_preedit(
    lapce: &Lapce,
    editor: impl Fn(
        &lapce_app::window_tab::WindowTabData,
    ) -> lapce_app::editor::EditorData
    + Send
    + 'static,
) -> Option<(String, usize)> {
    use floem::reactive::{SignalGet, SignalWith};
    lapce.with_app(move |app| {
        let windows = app.windows.get_untracked();
        let window = windows.values().next().expect("a window");
        let tabs = window.window_tabs.get_untracked();
        let (_, tab) = tabs.iter().next().expect("a window tab");
        editor(tab)
            .doc()
            .preedit
            .preedit
            .with_untracked(|p| p.as_ref().map(|p| (p.text.clone(), p.offset)))
    })
}

/// The preedit of the main split's active editor, with its offset.
fn active_editor_preedit(lapce: &Lapce) -> Option<(String, usize)> {
    use floem::reactive::SignalGet;
    tab_editor_preedit(lapce, |tab| {
        tab.main_split
            .active_editor
            .get_untracked()
            .expect("an active editor")
    })
}

fn ime_text_reaches_the_explorer_naming_box() {
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    lapce.settle();
    lapce.click_node("Label value=\"a.txt\"");
    lapce.settle();
    lapce.run_command("Rename File");
    lapce.settle();
    lapce.type_text("b");
    lapce.settle();
    let text =
        tab_editor_text(&lapce, |tab| tab.file_explorer.naming_editor_data.clone());
    assert_eq!(
        text, "b.txt",
        "the naming box, its file stem selected when it opened"
    );
}

fn ime_text_reaches_the_keyboard_shortcuts_search() {
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    lapce.settle();
    lapce.run_command("Open Keyboard Shortcuts");
    lapce.settle();
    let outline = lapce.snapshot();
    assert!(
        has_node(&outline, "Label value=\"Command Palette\""),
        "the shortcuts before the search; outline:\n{outline}"
    );
    lapce.type_text("close modal");
    lapce.settle();
    let outline = lapce.snapshot();
    assert!(
        has_node(&outline, "Label value=\"Close Modal\"")
            && !has_node(&outline, "Label value=\"Command Palette\""),
        "the search filters the shortcuts; outline:\n{outline}"
    );
}

/// Starts Lapce again on `fixture`'s profile and waits for it to show `open` labels of a.txt,
/// as it did before it ended.
fn a_txt_is_open_again(fixture: Fixture, open: usize) {
    let mut lapce = Lapce::start(fixture);
    lapce.wait_for("a.txt open again", |o| {
        count_nodes(o, "Label value=\"a.txt\"") == open
    });
}

#[cfg(feature = "automation")]
fn quitting_and_starting_again_reopens_the_file() {
    let fixture = Fixture::new().file("a.txt", "alpha\n");
    let mut lapce = Lapce::start(fixture.clone());
    open_confirmed(&mut lapce, "a.txt");
    let open = count_nodes(&lapce.snapshot(), "Label value=\"a.txt\"");
    lapce.quit();
    drop(lapce);
    a_txt_is_open_again(fixture, open);
}

// On macOS closing the last window leaves Lapce running.
#[cfg(all(feature = "automation", not(target_os = "macos")))]
fn closing_the_last_window_and_starting_again_reopens_the_file() {
    let fixture = Fixture::new()
        .file("a.txt", "alpha\n")
        .keymaps("[[keymaps]]\ncommand = \"close_window\"\nkey = \"Ctrl+Alt+F4\"\n");
    let mut lapce = Lapce::start(fixture.clone());
    open_confirmed(&mut lapce, "a.txt");
    let open = count_nodes(&lapce.snapshot(), "Label value=\"a.txt\"");
    lapce.close_the_last_window_by_key("F4", &["ctrl", "alt"]);
    drop(lapce);
    a_txt_is_open_again(fixture, open);
}

/// Clicks the first node starting with `role_and_name` by its accessibility action.
#[track_caller]
fn activate(lapce: &mut Lapce, role_and_name: &str) {
    let outline = lapce.snapshot();
    let node = find_node(&outline, role_and_name)
        .and_then(node_id)
        .unwrap_or_else(|| panic!("no {role_and_name}; outline:\n{outline}"));
    lapce.click(node);
    lapce.settle();
}

/// The first node starting with `role_and_name`, owned.
#[track_caller]
pub fn node_line(outline: &str, role_and_name: &str) -> String {
    find_node(outline, role_and_name)
        .unwrap_or_else(|| panic!("no {role_and_name}; outline:\n{outline}"))
        .to_string()
}

pub fn description_of(node: &str) -> Option<&str> {
    let rest = node.split(" description=\"").nth(1)?;
    rest.split('"').next()
}

fn has_state(node: &str, state: &str) -> bool {
    let end = node.find(" #").unwrap_or(node.len());
    node[..end].split(' ').any(|word| word == state)
}

fn three_files() -> Fixture {
    Fixture::new()
        .file("a.txt", "alpha\n")
        .file("b.txt", "beta\n")
        .file("c.txt", "gamma\n")
}

fn editor_tabs_are_named_selected_and_marked_preview_and_modified() {
    let mut lapce = Lapce::start(three_files());
    open_confirmed(&mut lapce, "a.txt");
    open_confirmed(&mut lapce, "b.txt");
    let outline = lapce.snapshot();
    assert!(
        has_node(&outline, "TabList"),
        "no TabList; outline:\n{outline}"
    );
    let (a, b) = (
        node_line(&outline, "Tab \"a.txt\""),
        node_line(&outline, "Tab \"b.txt\""),
    );
    assert!(
        !has_state(&a, "selected") && has_state(&b, "selected"),
        "b.txt's tab, opened last, is the selected one: {a} / {b}"
    );
    assert_eq!(
        (description_of(&a), description_of(&b)),
        (None, None),
        "confirmed, unmodified tabs carry no description"
    );

    activate(&mut lapce, "Tab \"a.txt\"");
    let outline = lapce.snapshot();
    assert!(
        has_state(&node_line(&outline, "Tab \"a.txt\""), "selected")
            && !has_state(&node_line(&outline, "Tab \"b.txt\""), "selected"),
        "an accessibility click selects a.txt's tab; outline:\n{outline}"
    );

    lapce.click_node("Label value=\"c.txt\"");
    lapce.settle();
    let c = node_line(&lapce.snapshot(), "Tab \"c.txt\"");
    assert_eq!(description_of(&c), Some("preview"), "{c}");
    lapce.focus_editor();
    lapce.go_to_location();
    let c = node_line(&lapce.snapshot(), "Tab \"c.txt\"");
    assert_eq!(
        description_of(&c),
        None,
        "confirmed, c.txt is no preview: {c}"
    );

    lapce.focus_editor();
    lapce.type_text("x");
    lapce.settle();
    let c = node_line(&lapce.snapshot(), "Tab \"c.txt\"");
    assert_eq!(description_of(&c), Some("modified"), "{c}");
    lapce.press_command_key("s", &[]);
    lapce.wait_for("saving c.txt clears modified", |o| {
        find_node(o, "Tab \"c.txt\"").is_some_and(|c| description_of(c).is_none())
    });

    let outline = lapce.snapshot();
    let close = subtree(&outline, "Tab \"c.txt\"")
        .and_then(|nodes| {
            nodes
                .into_iter()
                .find(|node| node.starts_with("Button \"Close\""))
        })
        .and_then(node_id)
        .unwrap_or_else(|| {
            panic!("no Close button in c.txt's tab; outline:\n{outline}")
        });
    lapce.click(close);
    lapce.settle();
    let outline = lapce.snapshot();
    assert!(
        !has_node(&outline, "Tab \"c.txt\"") && has_node(&outline, "Tab \"a.txt\""),
        "the Close button closes its own tab; outline:\n{outline}"
    );
}

fn a_changed_folder() -> Fixture {
    Fixture::new()
        .file("kept.txt", "kept\n")
        .file("dir/changed.txt", "before\n")
        .git("main", &[("dir/changed.txt", "after\n")])
}

fn the_explorer_is_a_tree_of_named_rows_with_expansion_and_git_status() {
    let mut lapce = Lapce::start(a_changed_folder());
    let outline = lapce.wait_for("dir contains changes", |o| {
        find_node(o, "TreeItem \"dir\"")
            .is_some_and(|dir| description_of(dir) == Some("contains changes"))
    });
    assert!(has_node(&outline, "Tree"), "no Tree; outline:\n{outline}");
    let dir = node_line(&outline, "TreeItem \"dir\"");
    assert!(has_state(&dir, "collapsed"), "{dir}");
    let kept = node_line(&outline, "TreeItem \"kept.txt\"");
    assert_eq!(
        description_of(&kept),
        None,
        "kept.txt has no change: {kept}"
    );
    assert!(
        !has_node(&outline, "TreeItem \"changed.txt\""),
        "a collapsed folder hides its children; outline:\n{outline}"
    );

    activate(&mut lapce, "TreeItem \"dir\"");
    let outline = lapce.snapshot();
    let dir = node_line(&outline, "TreeItem \"dir\"");
    assert!(
        has_state(&dir, "expanded") && has_state(&dir, "selected"),
        "{dir}"
    );
    let changed = node_line(&outline, "TreeItem \"changed.txt\"");
    assert_eq!(description_of(&changed), Some("modified"), "{changed}");
}

fn the_explorer_naming_box_is_named_for_what_it_does() {
    use lapce_rpc::file::{Duplicating, Naming, NamingState, NewNode, Renaming};
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    lapce.settle();
    let workspace = lapce.fixture.workspace().to_path_buf();
    let a = workspace.join("a.txt");
    let new_node = |is_dir| {
        Naming::NewNode(NewNode {
            state: NamingState::Naming,
            is_dir,
            base_path: workspace.clone(),
            editor_needs_reset: true,
        })
    };
    for (naming, name) in [
        (new_node(false), "New File"),
        (new_node(true), "New Folder"),
        (
            Naming::Renaming(Renaming {
                state: NamingState::Naming,
                path: a.clone(),
                editor_needs_reset: true,
            }),
            "Rename",
        ),
        (
            Naming::Duplicating(Duplicating {
                state: NamingState::Naming,
                path: a.clone(),
                editor_needs_reset: true,
            }),
            "Duplicate",
        ),
    ] {
        lapce.with_headless(move |lapce| {
            use floem::reactive::SignalUpdate;
            first_tab(lapce).file_explorer.naming.set(naming);
        });
        lapce.wait_for(&format!("the naming box named {name}"), |o| {
            has_node(o, &format!("TextInput \"{name}\""))
        });
    }
}

fn the_palette_input_and_rows_are_named_and_the_selected_row_moves() {
    let mut lapce = Lapce::start(three_files());
    lapce.settle();
    lapce.press_command_key("p", &["shift"]);
    lapce.settle();
    let input = "TextInput \"Type to narrow down results.\"";
    assert!(
        has_node(&lapce.snapshot(), input),
        "no palette input by name; outline:\n{}",
        lapce.snapshot()
    );
    lapce.type_keys("close");
    lapce.settle();
    let outline = lapce.snapshot();
    let input_node = node_line(&outline, input);
    assert!(
        input_node.contains("value=\":close\""),
        "the command palette's text, its prefix and what was typed: {input_node}"
    );
    assert!(
        has_node(&outline, "ListBox"),
        "no ListBox; outline:\n{outline}"
    );
    let rows: Vec<&str> = nodes(&outline)
        .filter(|node| node.starts_with("ListBoxOption \""))
        .collect();
    let names: Vec<String> = rows
        .iter()
        .map(|row| row.split('"').nth(1).unwrap().to_lowercase())
        .collect();
    let fuzzy = |name: &str| {
        let mut letters = name.chars();
        "close".chars().all(|c| letters.any(|n| n == c))
    };
    assert!(
        ["close window", "close modal", "close folder"]
            .iter()
            .all(|name| names.iter().any(|n| n == name))
            && names.iter().all(|name| fuzzy(name)),
        "the rows are the commands matching close, by name: {names:?}"
    );
    let with_keys = rows
        .iter()
        .filter(|row| {
            subtree(&outline, row).is_some_and(|under| {
                under.iter().any(|node| node.starts_with("Label value="))
            })
        })
        .count();
    assert!(
        with_keys > 0,
        "a command row holds its key label; outline:\n{outline}"
    );
    let selected = |outline: &str| {
        nodes(outline)
            .filter(|node| {
                node.starts_with("ListBoxOption \"") && has_state(node, "selected")
            })
            .map(|node| node.split('"').nth(1).unwrap().to_string())
            .collect::<Vec<_>>()
    };
    let first = selected(&outline);
    assert_eq!(first.len(), 1, "one selected row; outline:\n{outline}");
    lapce.press_key("ArrowDown", &[]);
    lapce.settle();
    let outline = lapce.snapshot();
    let second = selected(&outline);
    assert!(
        second.len() == 1 && second != first,
        "ArrowDown moves the selected row from {first:?}; outline:\n{outline}"
    );

    lapce.press_key("Escape", &[]);
    lapce.settle();
    lapce.press_command_key("p", &["shift"]);
    lapce.settle();
    lapce.type_keys("new file");
    lapce.settle();
    activate(&mut lapce, "ListBoxOption \"New File\"");
    lapce.wait_for("clicking New File opens Untitled-1", |o| {
        has_node(o, "Tab \"Untitled-1\"")
    });
}

fn the_keyboard_shortcuts_rows_are_named_and_hold_their_key_labels() {
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    lapce.settle();
    lapce.run_command("Open Keyboard Shortcuts");
    lapce.settle();
    let outline = lapce.snapshot();
    let search = "TextInput \"Search Key Bindings\"";
    assert!(
        has_node(&outline, search),
        "no search box; outline:\n{outline}"
    );
    let label = if cfg!(target_os = "macos") {
        "⇧⌘P"
    } else {
        "Ctrl+Shift+P"
    };
    let palette_rows: Vec<&str> = nodes(&outline)
        .filter(|node| node.starts_with("ListItem \"Command Palette\""))
        .collect();
    assert!(
        palette_rows.iter().any(|row| {
            subtree(&outline, row).is_some_and(|under| {
                under.iter().any(|node| {
                    node.starts_with(&format!("Label value=\"{label}\""))
                })
            })
        }),
        "a Command Palette row holds {label}; outline:\n{outline}"
    );
    lapce.type_text("close modal");
    lapce.settle();
    let outline = lapce.snapshot();
    assert!(
        has_node(&outline, "ListItem \"Close Modal\"")
            && !has_node(&outline, "ListItem \"Command Palette\""),
        "the search filters the rows; outline:\n{outline}"
    );
    assert!(
        node_line(&outline, search).contains("value=\"close modal\""),
        "the search box's value is the typed text; outline:\n{outline}"
    );
}

fn the_status_bar_branch_is_a_button_with_the_change_mark() {
    let mut lapce = Lapce::start(repository(true));
    let outline = lapce.wait_for("the branch shows main*", |o| {
        has_node(o, "Button \"Source Control\" value=\"main*\"")
    });
    for name in [
        "Toggle Left Panel",
        "Toggle Bottom Panel",
        "Toggle Right Panel",
    ] {
        assert!(
            has_node(&outline, &format!("Button \"{name}\"")),
            "no {name} button; outline:\n{outline}"
        );
    }
    let left = node_line(&outline, "Button \"Toggle Left Panel\"");
    assert!(
        has_state(&left, "checked"),
        "the left panel is shown: {left}"
    );
    activate(&mut lapce, "Button \"Toggle Left Panel\"");
    let left = node_line(&lapce.snapshot(), "Button \"Toggle Left Panel\"");
    assert!(
        !has_state(&left, "checked"),
        "the left panel is hidden: {left}"
    );
    activate(&mut lapce, "Button \"Source Control\" value=");
    lapce.wait_for(
        "the branch's click lists the branches in the palette",
        |o| has_node(o, "ListBoxOption \"main\""),
    );
}

fn a_tab_takes_an_accessibility_click_after_a_right_click() {
    let mut lapce = Lapce::start(
        Fixture::new()
            .file("a.txt", "alpha\n")
            .file("b.txt", "beta\n"),
    );
    open_confirmed(&mut lapce, "a.txt");
    open_confirmed(&mut lapce, "b.txt");
    let (x, y, w, h) = lapce.node_bounds("Tab \"a.txt\"");
    lapce.click_at_with("secondary", x + w / 2.0, y + h / 2.0);
    lapce.press_key("Escape", &[]);
    lapce.click_node("Tab \"b.txt\"");
    lapce.settle();
    activate(&mut lapce, "Tab \"a.txt\"");
    let outline = lapce.snapshot();
    let a = node_line(&outline, "Tab \"a.txt\"");
    assert!(
        has_state(&a, "selected"),
        "a.txt's tab after its click: {a}"
    );
}

fn a_right_click_on_the_status_bar_branch_lists_the_branches() {
    let mut lapce = Lapce::start(repository(true));
    lapce.wait_for("the branch shows main*", |o| {
        has_node(o, "Button \"Source Control\" value=\"main*\"")
    });
    let (x, y, w, h) = lapce.node_bounds("Button \"Source Control\" value=");
    lapce.click_at_with("secondary", x + w / 2.0, y + h / 2.0);
    lapce.wait_for(
        "the branch's right-click lists the branches in the palette",
        |o| has_node(o, "ListBoxOption \"main\""),
    );
}

fn the_status_bar_counts_errors_and_warnings() {
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    lapce.settle();
    let outline = lapce.snapshot();
    assert!(
        has_node(&outline, "Label \"Errors\" value=\"0\"")
            && has_node(&outline, "Label \"Warnings\" value=\"0\""),
        "no diagnostics; outline:\n{outline}"
    );
    let path = lapce.fixture.workspace().join("a.txt");
    lapce.with_headless(move |lapce| {
        use floem::reactive::SignalUpdate;
        use lsp_types::{Diagnostic, DiagnosticSeverity};
        let diagnostic = |severity| Diagnostic {
            severity: Some(severity),
            ..Diagnostic::default()
        };
        first_tab(lapce)
            .main_split
            .get_diagnostic_data(&path)
            .diagnostics
            .set(
                im::vector![
                    diagnostic(DiagnosticSeverity::ERROR).into(),
                    diagnostic(DiagnosticSeverity::WARNING).into(),
                    diagnostic(DiagnosticSeverity::WARNING).into(),
                ]
                .into(),
            );
    });
    lapce.settle();
    let outline = lapce.snapshot();
    assert!(
        has_node(&outline, "Label \"Errors\" value=\"1\"")
            && has_node(&outline, "Label \"Warnings\" value=\"2\""),
        "one error and two warnings; outline:\n{outline}"
    );
}

fn source_control_files_are_named_with_status_and_their_checkbox_toggles() {
    let mut lapce = Lapce::start(repository(true));
    lapce.open_source_control();
    let outline = lapce.wait_for("Source Control lists changed.txt", |o| {
        has_node(o, "ListBoxOption \"changed.txt\"")
    });
    let row = "ListBoxOption \"changed.txt\"";
    assert_eq!(
        description_of(&node_line(&outline, row)),
        Some("modified"),
        "outline:\n{outline}"
    );
    assert!(
        !has_node(&outline, "ListBoxOption \"kept.txt\""),
        "{outline}"
    );
    let checkbox = |outline: &str| {
        subtree(outline, row)
            .and_then(|under| {
                under
                    .into_iter()
                    .find(|node| node.starts_with("CheckBox"))
                    .map(str::to_string)
            })
            .unwrap_or_else(|| panic!("no CheckBox in the row; outline:\n{outline}"))
    };
    let before = checkbox(&outline);
    assert!(
        has_state(&before, "checked"),
        "included by default: {before}"
    );
    lapce.click(node_id(&before).unwrap());
    lapce.settle();
    let after = checkbox(&lapce.snapshot());
    assert!(
        !has_state(&after, "checked"),
        "excluded after a click: {after}"
    );
    activate(&mut lapce, row);
    lapce.wait_for("clicking changed.txt opens its diff in a tab", |o| {
        has_node(o, "Tab \"changed.txt")
    });
}

fn a_file_is_ticked_and_unticked_in_source_control_by_the_pointer() {
    let mut lapce = Lapce::start(repository(true));
    lapce.open_source_control();
    lapce.wait_for("changed.txt", |o| {
        has_node(o, "ListBoxOption \"changed.txt\"")
    });
    lapce.settle();
    let (x, y, w, h) = lapce.node_bounds("CheckBox checked");
    for checked in [false, true] {
        lapce.pointer_down("primary", x + w / 2.0, y + h / 2.0);
        lapce.settle();
        lapce.pointer_up("primary", x + w / 2.0, y + h / 2.0);
        lapce.settle();
        let outline = lapce.snapshot();
        let tick = node_line(&outline, "CheckBox");
        assert_eq!(has_state(&tick, "checked"), checked, "{tick}");
        assert!(!has_node(&outline, "Tab \"changed.txt"), "{outline}");
    }
    let (x, y, w, h) = lapce.node_bounds("ListBoxOption \"changed.txt\"");
    lapce.click_at(x + w - 15.0, y + h / 2.0);
    lapce.wait_for("a click on the status opens the diff", |o| {
        has_node(o, "Tab \"changed.txt")
    });
}

/// The arrow lies on the row.
fn a_click_on_the_arrow_of_a_file_in_the_problems_folds_it() {
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    lapce.settle();
    let path = lapce.fixture.workspace().join("a.txt");
    lapce.with_headless(move |lapce| {
        use floem::reactive::SignalUpdate;
        use lsp_types::{Diagnostic, DiagnosticSeverity};
        let diagnostic = Diagnostic {
            severity: Some(DiagnosticSeverity::ERROR),
            message: "a mistake".to_string(),
            ..Diagnostic::default()
        };
        let data = first_tab(lapce).main_split.get_diagnostic_data(&path);
        data.diagnostics.set(im::vector![diagnostic.into()].into());
    });
    lapce.click_panel_switcher("Problems");
    let mistake = "Label value=\"a mistake\"";
    let outline = lapce.wait_for("the mistake", |o| has_node(o, mistake));
    let under = subtree(&outline, "Group \"Problems\"").unwrap();
    let file = under
        .iter()
        .find(|node| node.starts_with("Label value=\"a.txt\""))
        .and_then(|node| bounds(node))
        .unwrap();
    let arrow = under
        .iter()
        .filter(|node| node.starts_with("Image"))
        .filter_map(|node| bounds(node))
        .find(|(_, y, ..)| (file.1..file.1 + file.3).contains(y))
        .unwrap();
    for is_open in [false, true] {
        lapce.click_at(arrow.0 + arrow.2 / 2.0, arrow.1 + arrow.3 / 2.0);
        lapce.settle();
        assert_eq!(has_node(&lapce.snapshot(), mistake), is_open);
    }
}

fn a_click_on_the_icon_of_a_related_place_in_the_problems_opens_it() {
    let fixture = Fixture::new()
        .file("a.txt", "alpha\n")
        .file("b.txt", "one\ntwo words\nthree\n");
    let mut lapce = Lapce::start(fixture);
    lapce.settle();
    let folder = lapce.fixture.workspace().to_path_buf();
    lapce.with_headless(move |lapce| {
        use floem::reactive::SignalUpdate;
        use lsp_types::{
            Diagnostic, DiagnosticRelatedInformation, DiagnosticSeverity, Location,
            Position, Range, Url,
        };
        let place = |line, character, message: &str| {
            let at = Position::new(line, character);
            DiagnosticRelatedInformation {
                location: Location {
                    uri: Url::from_file_path(folder.join("b.txt")).unwrap(),
                    range: Range::new(at, at),
                },
                message: message.to_string(),
            }
        };
        let diagnostic = Diagnostic {
            severity: Some(DiagnosticSeverity::ERROR),
            message: "a mistake".to_string(),
            related_information: Some(vec![
                place(1, 4, "begun here"),
                place(2, 0, "ends here"),
            ]),
            ..Diagnostic::default()
        };
        let path = folder.join("a.txt");
        let data = first_tab(lapce).main_split.get_diagnostic_data(&path);
        data.diagnostics.set(im::vector![diagnostic.into()].into());
    });
    lapce.click_panel_switcher("Problems");
    // Counted from 1, as the status bar does.
    let place = "Label value=\"b.txt [2, 5]: begun here\"";
    let outline = lapce.wait_for("the place", |o| has_node(o, place));
    assert!(
        has_node(&outline, "Label value=\"b.txt [3, 1]: ends here\""),
        "{outline}"
    );
    let row = bounds(&node_line(&outline, place)).unwrap();
    let icon = subtree(&outline, "Group \"Problems\"")
        .unwrap()
        .into_iter()
        .filter(|node| node.starts_with("Image"))
        .filter_map(bounds)
        .find(|(_, y, ..)| (row.1..row.1 + row.3).contains(y))
        .unwrap();
    lapce.click_at(icon.0 + icon.2 / 2.0, icon.1 + icon.3 / 2.0);
    lapce.wait_for("b.txt", |o| has_node(o, "Tab \"b.txt\""));
}

fn the_panel_switcher_button_shows_its_panel_and_is_selected() {
    let mut lapce = Lapce::start(repository(true));
    lapce.settle();
    let switcher = |outline: &str| {
        nodes(outline)
            .find(|node| {
                node.starts_with("Button \"Source Control\"")
                    && !node.contains("value=")
            })
            .map(str::to_string)
            .unwrap_or_else(|| {
                panic!("no Source Control switcher; outline:\n{outline}")
            })
    };
    let outline = lapce.snapshot();
    let before = switcher(&outline);
    assert!(!has_state(&before, "selected"), "{before}");
    let lines: Vec<&str> = outline.lines().collect();
    let depth = |line: &str| line.len() - line.trim_start().len();
    for (i, line) in lines.iter().enumerate() {
        let panel = [
            "File Explorer",
            "Source Control",
            "Plugins",
            "Search",
            "Problems",
            "Debug",
            "Terminal",
            "Call Hierarchy",
            "Document Symbol",
            "References",
            "Implementation",
        ]
        .iter()
        .any(|name| line.trim().starts_with(&format!("Button \"{name}\" ")));
        if panel && !line.contains(" value=") {
            let sibling = lines[i + 1..]
                .iter()
                .find(|next| depth(next) <= depth(line))
                .map(|next| next.trim());
            assert!(
                !sibling.is_some_and(|next| next.starts_with("Label value=\"\"")),
                "an empty label follows {line}; outline:\n{outline}"
            );
        }
    }
    lapce.click(node_id(&before).unwrap());
    lapce.settle();
    let outline = lapce.snapshot();
    let after = switcher(&outline);
    assert!(has_state(&after, "selected"), "{after}");
    assert!(
        has_node(&outline, "ListBoxOption \"changed.txt\""),
        "the Source Control panel shows; outline:\n{outline}"
    );
}

fn the_editor_value_is_the_documents_text() {
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    open_confirmed(&mut lapce, "a.txt");
    let outline = lapce.snapshot();
    assert!(
        has_node(&outline, "MultilineTextInput value=\"alpha\\n\""),
        "outline:\n{outline}"
    );
    lapce.focus_editor();
    lapce.press_key("Home", &[]);
    lapce.type_text("x");
    lapce.settle();
    let outline = lapce.snapshot();
    assert!(
        nodes(&outline).any(|node| node.starts_with("MultilineTextInput value=\"")
            && node.contains('x')
            && node.contains("alpha")),
        "the typed text is in the value; outline:\n{outline}"
    );
}

/// A node in a stream update, by role and name.
fn sent<'a>(
    update: &'a floem::accesskit::TreeUpdate,
    role: floem::accesskit::Role,
    name: &str,
) -> Option<&'a floem::accesskit::Node> {
    update
        .nodes
        .iter()
        .map(|(_, node)| node)
        .find(|node| node.role() == role && node.label() == Some(name))
}

fn each_state_reaches_the_semantics_stream_without_a_frame() {
    let mut lapce = Lapce::start(
        Fixture::new()
            .file("a.txt", "alpha\n")
            .file("b.txt", "beta\n")
            .file("dir/c.txt", "gamma\n")
            .git("main", &[]),
    );
    open_confirmed(&mut lapce, "a.txt");
    open_confirmed(&mut lapce, "b.txt");
    lapce.press_command_key("p", &["shift"]);
    lapce.settle();
    let workspace = lapce.fixture.workspace().to_path_buf();
    let (a, b, dir) = (
        workspace.join("a.txt"),
        workspace.join("b.txt"),
        workspace.join("dir"),
    );
    let failures = lapce.with_headless(move |lapce| {
        use floem::{
            accessibility::TreeUpdates,
            accesskit::{Role, Toggled},
            reactive::{SignalGet, SignalUpdate},
            window::Window,
        };
        use lapce_app::panel::{kind::PanelKind, position::PanelContainerPosition};
        use lapce_rpc::{
            file::{FileNodeViewKind, Naming, NamingState, NewNode},
            source_control::FileDiff,
        };
        let root = Window::from(lapce.app.windows()[0])
            .root_view()
            .expect("a root view");
        let mut updates = TreeUpdates::new(root);
        let _ = updates.next_update();
        let tab = first_tab(lapce);
        let main_split = &tab.main_split;
        let editor_tab = *main_split
            .editor_tabs
            .get_untracked()
            .values()
            .next()
            .unwrap();
        let editor_b = main_split
            .editors
            .editor_untracked(match &editor_tab.get_untracked().children[1].2 {
                lapce_app::editor_tab::EditorTabChild::Editor(id) => *id,
                other => panic!("b.txt's tab child is {other:?}"),
            })
            .unwrap();
        let editor_a = main_split
            .editors
            .editor_untracked(match &editor_tab.get_untracked().children[0].2 {
                lapce_app::editor_tab::EditorTabChild::Editor(id) => *id,
                other => panic!("a.txt's tab child is {other:?}"),
            })
            .unwrap();
        let mut failures = Vec::new();
        let mut check = |what: &str, ok: bool| {
            if !ok {
                failures.push(what.to_string());
            }
        };

        editor_tab.update(|editor_tab| editor_tab.active = 0);
        let update = updates.next_update();
        check(
            "a.txt's tab selected",
            sent(&update, Role::Tab, "a.txt")
                .is_some_and(|n| n.is_selected() == Some(true)),
        );

        editor_a.confirmed.set(false);
        let update = updates.next_update();
        check(
            "a.txt's tab preview",
            sent(&update, Role::Tab, "a.txt")
                .is_some_and(|n| n.description() == Some("preview")),
        );

        editor_a
            .doc()
            .reload(floem_rope::Rope::from("changed\n"), false);
        let update = updates.next_update();
        check(
            "a.txt's tab modified",
            sent(&update, Role::Tab, "a.txt")
                .is_some_and(|n| n.description() == Some("preview, modified")),
        );

        editor_tab.update(|editor_tab| editor_tab.active = 1);
        let _ = updates.next_update();
        editor_b
            .doc()
            .reload(floem_rope::Rope::from("changed b\n"), false);
        let update = updates.next_update();
        check(
            "the editor's value",
            update.nodes.iter().any(|(_, n)| {
                n.role() == Role::MultilineTextInput
                    && n.value() == Some("changed b\n")
            }),
        );

        tab.file_explorer
            .select
            .set(Some(FileNodeViewKind::Path(b.clone())));
        let update = updates.next_update();
        check(
            "b.txt's explorer row selected",
            sent(&update, Role::TreeItem, "b.txt")
                .is_some_and(|n| n.is_selected() == Some(true)),
        );

        tab.source_control.file_diffs.update(|diffs| {
            diffs.insert(a.clone(), (FileDiff::Modified(a.clone()), true));
        });
        let update = updates.next_update();
        check(
            "a.txt's explorer row modified",
            sent(&update, Role::TreeItem, "a.txt")
                .is_some_and(|n| n.description() == Some("modified")),
        );
        check(
            "the branch's change mark",
            sent(&update, Role::Button, "Source Control")
                .is_some_and(|n| n.value() == Some("main*")),
        );

        main_split.get_diagnostic_data(&a).diagnostics.set(
            im::vector![
                lsp_types::Diagnostic {
                    severity: Some(lsp_types::DiagnosticSeverity::ERROR),
                    ..lsp_types::Diagnostic::default()
                }
                .into()
            ]
            .into(),
        );
        let update = updates.next_update();
        check(
            "the error count",
            sent(&update, Role::Label, "Errors")
                .is_some_and(|n| n.value() == Some("1")),
        );

        tab.palette.index.set(1);
        let update = updates.next_update();
        check(
            "the palette's selected row",
            update.nodes.iter().any(|(_, n)| {
                n.role() == Role::ListBoxOption && n.is_selected() == Some(true)
            }),
        );

        tab.palette
            .input_editor
            .doc()
            .reload(floem_rope::Rope::from("typed"), false);
        lapce.app.settle().unwrap();
        let update = updates.next_update();
        check(
            "the palette input's value",
            update.nodes.iter().any(|(_, n)| {
                n.role() == Role::TextInput && n.value() == Some("typed")
            }),
        );

        main_split.get_diagnostic_data(&b).diagnostics.set(
            im::vector![
                lsp_types::Diagnostic {
                    severity: Some(lsp_types::DiagnosticSeverity::WARNING),
                    ..lsp_types::Diagnostic::default()
                }
                .into()
            ]
            .into(),
        );
        let update = updates.next_update();
        check(
            "the warning count",
            sent(&update, Role::Label, "Warnings")
                .is_some_and(|n| n.value() == Some("1")),
        );

        tab.file_explorer.toggle_expand(&dir);
        lapce.app.settle().unwrap();
        let update = updates.next_update();
        check(
            "dir's explorer row expanded",
            sent(&update, Role::TreeItem, "dir")
                .is_some_and(|n| n.is_expanded() == Some(true)),
        );

        tab.source_control.file_diffs.update(|diffs| {
            let c = dir.join("c.txt");
            diffs.insert(c.clone(), (FileDiff::Modified(c), true));
        });
        let update = updates.next_update();
        check(
            "dir's explorer row contains changes",
            sent(&update, Role::TreeItem, "dir")
                .is_some_and(|n| n.description() == Some("contains changes")),
        );

        let new_node = |is_dir| {
            Naming::NewNode(NewNode {
                state: NamingState::Naming,
                is_dir,
                base_path: workspace.clone(),
                editor_needs_reset: true,
            })
        };
        tab.file_explorer.naming.set(new_node(false));
        lapce.app.settle().unwrap();
        let _ = updates.next_update();
        tab.file_explorer.naming.update(|naming| {
            if let Naming::NewNode(new) = naming {
                new.is_dir = true;
            }
        });
        lapce.app.settle().unwrap();
        let update = updates.next_update();
        check(
            "the naming box's name",
            update
                .nodes
                .iter()
                .any(|(_, n)| n.label() == Some("New Folder")),
        );
        tab.file_explorer.naming.set(Naming::None);
        let _ = updates.next_update();

        tab.panel
            .toggle_container_visual(&PanelContainerPosition::Bottom);
        let update = updates.next_update();
        check(
            "the bottom panel toggle",
            sent(&update, Role::Button, "Toggle Bottom Panel")
                .is_some_and(|n| n.toggled() == Some(Toggled::False)),
        );

        tab.panel
            .hide_panel(&lapce_app::panel::kind::PanelKind::FileExplorer);
        let update = updates.next_update();
        check(
            "the left panel toggle",
            sent(&update, Role::Button, "Toggle Left Panel")
                .is_some_and(|n| n.toggled() == Some(Toggled::False)),
        );
        check(
            "the File Explorer switcher",
            sent(&update, Role::Button, "File Explorer")
                .is_some_and(|n| n.is_selected() != Some(true)),
        );

        tab.panel
            .toggle_container_visual(&PanelContainerPosition::Right);
        let update = updates.next_update();
        check(
            "the right panel toggle",
            sent(&update, Role::Button, "Toggle Right Panel")
                .is_some_and(|n| n.toggled() == Some(Toggled::True)),
        );

        tab.panel.show_panel(&PanelKind::SourceControl);
        lapce.app.settle().unwrap();
        let _ = updates.next_update();
        tab.source_control.file_diffs.update(|diffs| {
            if let Some((_, checked)) = diffs.get_mut(&a) {
                *checked = false;
            }
        });
        lapce.app.settle().unwrap();
        let update = updates.next_update();
        check(
            "a.txt's Source Control checkbox",
            update.nodes.iter().any(|(_, n)| {
                n.role() == Role::CheckBox && n.toggled() == Some(Toggled::False)
            }),
        );
        failures
    });
    assert!(
        failures.is_empty(),
        "changes the stream did not report: {failures:?}"
    );
}

fn close_all_closes_a_group_whose_last_tab_is_active() {
    let mut lapce = Lapce::start(
        Fixture::new()
            .file("a.txt", "alpha\n")
            .file("b.txt", "beta\n"),
    );
    for file in ["a.txt", "b.txt"] {
        open_confirmed(&mut lapce, file);
    }
    lapce.click_node("Button \"Close All\"");
    lapce.wait_for("no tab is left", |o| !has_node(o, "Tab "));
}

/// Closes the last window by the platform's close request, with no Lapce command and so no
/// command's own session save, then starts Lapce again on the same profile.
fn closing_the_last_window_by_request_and_starting_again_reopens_the_file() {
    let fixture = Fixture::new().file("a.txt", "alpha\n");
    let mut lapce = Lapce::start(fixture.clone());
    open_confirmed(&mut lapce, "a.txt");
    let open = count_nodes(&lapce.snapshot(), "Label value=\"a.txt\"");
    lapce.close_the_last_window_by_request();
    drop(lapce);
    a_txt_is_open_again(fixture, open);
}

fn a_terminal_that_ends_after_lapce_stopped_does_not_hold_up_the_next_lapce() {
    let fixture = Fixture::new().file("a.txt", "alpha\n");
    let mut lapce = Lapce::start(fixture.clone());
    lapce.settle();
    let (_, proxy) = lapce.proxies().remove(0);
    lapce.close_the_last_window_by_request();
    drop(lapce);
    proxy.terminal_process_stopped(TermId::next(), None);
    let mut lapce = Lapce::start(fixture);
    lapce.settle();
}

/// The first of two windows runs on after the second has closed.
fn a_terminal_that_ends_after_its_window_closed_does_not_hold_up_lapce() {
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    lapce.settle();
    let (first, _) = lapce.proxies().remove(0);
    lapce.run_command("New Window");
    let (second, proxy) = lapce
        .proxies()
        .into_iter()
        .find(|(window, _)| *window != first)
        .expect("a second window");
    lapce.close_by_request(second);
    lapce.settle();
    assert_eq!(lapce.windows().len(), 1, "windows after the close");
    proxy.terminal_process_stopped(TermId::next(), None);
    // The proxy's thread marks a notification it still takes as pending.
    std::thread::sleep(Duration::from_millis(100));
    lapce.settle();
}

fn a_middle_click_on_a_tab_closes_it_and_keeps_the_selected_tab() {
    let mut lapce = Lapce::start(three_files());
    open_confirmed(&mut lapce, "a.txt");
    open_confirmed(&mut lapce, "b.txt");
    open_confirmed(&mut lapce, "c.txt");
    let (x, y, w, h) = lapce.node_bounds("Tab \"c.txt\"");
    lapce.click_at_with("middle", x + w / 2.0, y + h / 2.0);
    lapce.settle();
    let outline = lapce.snapshot();
    let selected: Vec<&str> = outline
        .lines()
        .map(str::trim_start)
        .filter(|line| line.starts_with("Tab \"") && has_state(line, "selected"))
        .collect();
    assert!(
        find_node(&outline, "Tab \"c.txt\"").is_none()
            && selected.len() == 1
            && selected[0].starts_with("Tab \"b.txt\""),
        "after a middle click on the last tab, c.txt, b.txt is the one selected tab; \
         selected: {selected:?}; outline:\n{outline}"
    );
    assert_eq!(lapce.windows().len(), 1, "Lapce runs on with its window");
}

/// The editors on a.txt, each with its text and its selections, oldest first.
fn a_txt_carets(lapce: &Lapce) -> Vec<(String, Vec<(usize, usize)>)> {
    use floem::reactive::SignalWith;
    lapce.with_app(|app| {
        a_txt_editors(app)
            .iter()
            .map(|editor| {
                let text = editor.doc().buffer.with_untracked(|b| b.to_string());
                let regions = editor.cursor().with_untracked(|cursor| {
                    cursor
                        .regions_iter()
                        .map(|(start, end, _)| (start, end))
                        .collect()
                });
                (text, regions)
            })
            .collect()
    })
}

fn a_txt_editors(
    app: &lapce_app::app::AppData,
) -> Vec<lapce_app::editor::EditorData> {
    use floem::reactive::SignalWith;
    let tab = app.active_window_tab().unwrap();
    let mut editors: Vec<_> = tab.main_split.editors.with_editors_untracked(|e| {
        e.values()
            .filter(|editor| {
                editor.doc().content.with_untracked(|content| {
                    content.path().is_some_and(|path| path.ends_with("a.txt"))
                })
            })
            .cloned()
            .collect()
    });
    editors.sort_by_key(|editor| editor.id().to_raw());
    editors
}

/// Selects `regions` in the `nth` editor on a.txt.
fn select_in_a_txt(lapce: &mut Lapce, nth: usize, regions: &[(usize, usize)]) {
    use floem::reactive::SignalUpdate;
    let regions = regions.to_vec();
    lapce.with_app(move |app| {
        let mut selection = lapce_core::selection::Selection::new();
        for (start, end) in regions {
            selection.add_region(lapce_core::selection::SelRegion::new(
                start,
                end,
                lapce_core::cursor::CursorAffinity::Backward,
                None,
            ));
        }
        a_txt_editors(app)[nth]
            .cursor()
            .update(|cursor| cursor.set_insert(selection));
    });
    lapce.settle();
}

/// Reports `text` as what another program wrote to a.txt, as the proxy does. A write to the
/// file itself can be read half done.
fn a_txt_written_outside(lapce: &mut Lapce, text: &'static str) {
    use floem::reactive::SignalGet;
    lapce.with_app(move |app| {
        let editor = a_txt_editors(app).remove(0);
        let path = editor
            .doc()
            .content
            .get_untracked()
            .path()
            .cloned()
            .unwrap();
        app.active_window_tab()
            .unwrap()
            .main_split
            .open_file_changed(
                &path,
                &lapce_rpc::core::FileChanged::Change(text.to_string()),
                None,
            );
    });
    lapce.settle();
    assert_eq!(a_txt_carets(lapce)[0].0, text, "the new text");
}

fn a_letter_after_another_program_made_the_file_shorter_goes_to_its_end() {
    a_key_after_a_shorter_file("x", "o\nx");
}

fn enter_after_another_program_made_the_file_shorter_adds_a_line_at_its_end() {
    a_key_after_a_shorter_file("Enter", "o\n\n");
}

/// Presses `key` with the caret at the end of a file that another program then made shorter.
fn a_key_after_a_shorter_file(key: &str, text: &str) {
    let mut lapce =
        Lapce::start(Fixture::new().file("a.txt", "alpha\nbeta\ngamma\n"));
    open_confirmed(&mut lapce, "a.txt");
    lapce.focus_editor();
    lapce.press_command_key("End", &[]);
    lapce.settle();
    a_txt_written_outside(&mut lapce, "o\n");
    lapce.press_key(key, &[]);
    lapce.settle();
    assert_eq!(
        a_txt_carets(&lapce),
        [(text.to_string(), vec![(text.len(), text.len())])],
        "after {key}"
    );
}

/// The selections in a.txt after another program wrote `after` over `before`.
fn selections_after_a_write(
    before: &str,
    regions: &[(usize, usize)],
    after: &'static str,
) -> Vec<(usize, usize)> {
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", before));
    open_confirmed(&mut lapce, "a.txt");
    lapce.focus_editor();
    select_in_a_txt(&mut lapce, 0, regions);
    a_txt_written_outside(&mut lapce, after);
    let (_, selections) = a_txt_carets(&lapce).remove(0);
    selections
}

fn selections_move_with_the_text_another_program_changed() {
    // Above the change, from inside it to below it, and below it.
    assert_eq!(
        selections_after_a_write(
            "one two\nthree\nfour five\n",
            &[(4, 7), (9, 16), (19, 23)],
            "one two\n3\nfour five\n",
        ),
        [(4, 7), (9, 12), (15, 19)]
    );
}

fn a_caret_in_what_another_program_changed_stays_between_two_characters() {
    assert_eq!(
        selections_after_a_write("a12345b\n", &[(2, 2)], "a\u{e9}\u{e9}b\n"),
        [(5, 5)]
    );
}

fn a_caret_in_unsaved_text_is_there_again_after_a_restart() {
    let fixture = Fixture::new().file("a.txt", "alpha\nbeta\n");
    let mut lapce = Lapce::start(fixture.clone());
    open_confirmed(&mut lapce, "a.txt");
    lapce.focus_editor();
    select_in_a_txt(&mut lapce, 0, &[(0, 0)]);
    lapce.type_text("one two ");
    select_in_a_txt(&mut lapce, 0, &[(4, 4)]);
    let before = a_txt_carets(&lapce);
    assert_eq!(before[0].1, [(4, 4)]);
    lapce.close_the_last_window_by_request();
    drop(lapce);
    let mut lapce = Lapce::start(fixture);
    lapce.settle();
    assert_eq!(a_txt_carets(&lapce), before);
}

fn a_file_made_shorter_while_lapce_was_closed_opens_with_its_caret_at_the_end() {
    let fixture = Fixture::new().file("a.txt", "alpha\nbeta\n");
    let mut lapce = Lapce::start(fixture.clone());
    open_confirmed(&mut lapce, "a.txt");
    lapce.focus_editor();
    lapce.press_command_key("End", &[]);
    lapce.settle();
    lapce.close_the_last_window_by_request();
    drop(lapce);
    std::fs::write(fixture.workspace().join("a.txt"), "o\n").unwrap();
    let mut lapce = Lapce::start(fixture);
    lapce.wait_for("a.txt open again", |o| {
        has_node(o, "MultilineTextInput value=\"o\\n\"")
    });
    lapce.type_text("x");
    lapce.settle();
    assert_eq!(a_txt_carets(&lapce), [("o\nx".to_string(), vec![(3, 3)])]);
}

fn snippet_placeholders_move_with_the_text() {
    use floem::reactive::{SignalGet, SignalUpdate};
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "one\ntwo\n"));
    open_confirmed(&mut lapce, "a.txt");
    lapce.with_app(|app| {
        a_txt_editors(app)[0]
            .snippet
            .set(Some(vec![(1, (0, 3)), (2, (4, 7))]));
    });
    let placeholders = |lapce: &Lapce| {
        lapce.with_app(|app| a_txt_editors(app)[0].snippet.get_untracked())
    };
    a_txt_written_outside(&mut lapce, "ones\ntwo\n");
    assert_eq!(placeholders(&lapce), Some(vec![(1, (0, 3)), (2, (5, 8))]));

    // One that is typed into takes in what is typed.
    lapce.focus_editor();
    select_in_a_txt(&mut lapce, 0, &[(0, 0)]);
    lapce.type_text("x");
    lapce.settle();
    assert_eq!(placeholders(&lapce), Some(vec![(1, (0, 4)), (2, (6, 9))]));
    select_in_a_txt(&mut lapce, 0, &[(4, 4)]);
    lapce.type_text("y");
    lapce.settle();
    assert_eq!(
        placeholders(&lapce),
        Some(vec![(1, (0, 5)), (2, (7, 10))]),
        "after typing at the first one's end"
    );
}

fn every_editor_on_a_file_keeps_its_caret_within_the_text() {
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\nbeta\n"));
    split_a_file(&mut lapce);
    select_in_a_txt(&mut lapce, 0, &[(11, 11)]);
    select_in_a_txt(&mut lapce, 1, &[(2, 2)]);
    a_txt_written_outside(&mut lapce, "al\n");
    let text = "al\n".to_string();
    assert_eq!(
        a_txt_carets(&lapce),
        [(text.clone(), vec![(3, 3)]), (text, vec![(2, 2)])],
        "after another program's change"
    );

    // An edit in one of the two editors.
    select_in_a_txt(&mut lapce, 0, &[(0, 3)]);
    select_in_a_txt(&mut lapce, 1, &[(3, 3)]);
    lapce.type_text("x");
    lapce.settle();
    let text = "x".to_string();
    assert_eq!(
        a_txt_carets(&lapce),
        [(text.clone(), vec![(1, 1)]), (text, vec![(1, 1)])],
        "after an edit of the whole text in one of the two"
    );
    select_in_a_txt(&mut lapce, 0, &[(0, 0)]);
    lapce.type_text("y");
    lapce.settle();
    let text = "yx".to_string();
    assert_eq!(
        a_txt_carets(&lapce),
        [(text.clone(), vec![(1, 1)]), (text, vec![(2, 2)])],
        "after an edit of a part of the text"
    );
}

fn a_caret_where_another_split_types_goes_behind_the_text() {
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\nbeta\n"));
    split_a_file(&mut lapce);
    select_in_a_txt(&mut lapce, 0, &[(2, 2)]);
    select_in_a_txt(&mut lapce, 1, &[(2, 2)]);
    lapce.type_text("xy");
    lapce.settle();
    let text = "alxypha\nbeta\n".to_string();
    assert_eq!(
        a_txt_carets(&lapce),
        [(text.clone(), vec![(4, 4)]), (text, vec![(4, 4)])]
    );
}

fn ctrl_u_after_typing_over_the_text_keeps_the_caret_within_it() {
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\nbeta\n"));
    open_confirmed(&mut lapce, "a.txt");
    lapce.focus_editor();
    select_in_a_txt(&mut lapce, 0, &[(11, 11)]);
    lapce.press_command_key("a", &[]);
    lapce.press_key("x", &[]);
    lapce.press_command_key("u", &[]);
    lapce.settle();
    assert_eq!(a_txt_carets(&lapce), [("x".to_string(), vec![(1, 1)])]);
    lapce.press_key("y", &[]);
    lapce.settle();
    assert_eq!(a_txt_carets(&lapce), [("xy".to_string(), vec![(2, 2)])]);
}

/// The caret was below the change and is above it, so only the earlier one moves.
fn ctrl_u_after_another_program_made_the_file_shorter_keeps_the_caret_within_it() {
    let mut lapce =
        Lapce::start(Fixture::new().file("a.txt", "alpha\nbeta\ngamma\n"));
    open_confirmed(&mut lapce, "a.txt");
    lapce.focus_editor();
    select_in_a_txt(&mut lapce, 0, &[(14, 14)]);
    select_in_a_txt(&mut lapce, 0, &[(0, 0)]);
    a_txt_written_outside(&mut lapce, "alpha\ngamma\n");
    lapce.press_command_key("u", &[]);
    lapce.settle();
    assert_eq!(a_txt_carets(&lapce)[0].1, [(9, 9)], "in gamma, as before");
}

fn an_undo_keeps_which_caret_was_made_last() {
    use floem::reactive::SignalWith;
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "foo foo foo\n"));
    open_confirmed(&mut lapce, "a.txt");
    lapce.focus_editor();
    select_in_a_txt(&mut lapce, 0, &[(8, 11), (0, 3)]);
    let last = |lapce: &Lapce| {
        lapce.with_app(|app| {
            a_txt_editors(app)[0]
                .cursor()
                .with_untracked(|c| c.offset())
        })
    };
    assert_eq!(last(&lapce), 3, "the first foo was selected last");
    lapce.press_key("x", &[]);
    lapce.press_command_key("z", &[]);
    lapce.settle();
    assert_eq!(a_txt_carets(&lapce)[0].1, [(0, 3), (8, 11)]);
    assert_eq!(last(&lapce), 3, "after the undo");
}

/// As a formatter does that answers with one edit.
fn a_text_replaced_whole_by_an_edit_keeps_what_stands_on_its_lines() {
    let before = "alpha\nbeta\ngamma\ndelta\nend\n";
    let after = "  alpha\nnew\nbeta\ngamma!\ndelta\nend\n";
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", before));
    split_a_file(&mut lapce);
    let at = |text: &str, line: &str| text.find(line).unwrap() + 2;
    let carets = |lapce: &Lapce| {
        let carets = a_txt_carets(lapce).into_iter();
        carets
            .map(|(_, regions)| regions[0].0)
            .collect::<Vec<usize>>()
    };
    let in_both = |text| [at(text, "delta"), at(text, "gamma")];
    for (nth, place) in in_both(before).into_iter().enumerate() {
        select_in_a_txt(&mut lapce, nth, &[(place, place)]);
    }
    lapce.with_app(move |app| {
        let whole = lsp_types::Range {
            start: lsp_types::Position::new(0, 0),
            end: lsp_types::Position::new(5, 0),
        };
        let edit = lsp_types::TextEdit::new(whole, after.to_string());
        a_txt_editors(app)[0].do_text_edit(&[edit]);
    });
    lapce.settle();
    assert_eq!(a_txt_carets(&lapce)[0].0, after);
    assert_eq!(carets(&lapce), in_both(after), "after the edit");
    lapce.focus_editor();
    lapce.press_command_key("z", &[]);
    lapce.settle();
    assert_eq!(a_txt_carets(&lapce)[0].0, before);
    assert_eq!(carets(&lapce), in_both(before), "after its undo");
}

/// The caret of the second pane on a.txt after `key` over the whole text in the first, and after
/// the undo of it.
fn other_caret_after(key: &str, text: &str) -> [usize; 2] {
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\nbeta\ngamma"));
    split_a_file(&mut lapce);
    select_in_a_txt(&mut lapce, 1, &[(13, 13)]);
    lapce.focus_editor();
    lapce.press_command_key("a", &[]);
    lapce.press_key(key, &[]);
    lapce.settle();
    let after = a_txt_carets(&lapce).remove(1);
    assert_eq!(after.0, text);
    lapce.press_command_key("z", &[]);
    lapce.settle();
    let undone = a_txt_carets(&lapce).remove(1);
    assert_eq!(undone.0, "alpha\nbeta\ngamma");
    [after.1[0].0, undone.1[0].0]
}

fn a_letter_over_the_whole_text_and_its_undo_leave_the_other_pane_at_the_start() {
    let [after, undone] = other_caret_after("q", "q");
    assert!(after <= 1 && undone <= 5, "{after}, then {undone}");
}

fn a_text_deleted_whole_and_its_undo_leave_the_other_pane_at_the_start() {
    assert_eq!(other_caret_after("Backspace", ""), [0, 0]);
}

fn undo_and_redo_of_another_programs_change_keep_the_caret_within_the_text() {
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\nbeta\n"));
    open_confirmed(&mut lapce, "a.txt");
    lapce.focus_editor();
    // One write is often reported twice.
    a_txt_written_outside(&mut lapce, "o\n");
    a_txt_written_outside(&mut lapce, "o\n");
    let end = |lapce: &mut Lapce| {
        lapce.press_command_key("End", &[]);
        lapce.settle();
    };
    end(&mut lapce);
    lapce.press_command_key("z", &[]);
    lapce.settle();
    assert_eq!(a_txt_carets(&lapce)[0].0, "alpha\nbeta\n", "one undo");
    end(&mut lapce);
    lapce.run_command("Redo");
    lapce.type_text("x");
    lapce.settle();
    assert_eq!(a_txt_carets(&lapce), [("o\nx".to_string(), vec![(3, 3)])]);
}

/// Lapce on a.rs, holding `fn main() {}`, with `key` bound to toggle_line_comment in the user
/// keymaps, the cursor on the line.
fn line_comment_bound_to(key: &str) -> Lapce {
    let mut lapce =
        Lapce::start(Fixture::new().file("a.rs", "fn main() {}\n").keymaps(
            &format!(
                "[[keymaps]]\nkey = \"{key}\"\ncommand = \"toggle_line_comment\"\n"
            ),
        ));
    open_confirmed(&mut lapce, "a.rs");
    lapce.focus_editor();
    lapce.press_key("ArrowUp", &[]);
    lapce.settle();
    lapce
}

const COMMENTED: &str = "MultilineTextInput value=\"// fn main() {}\\n\"";

fn a_forward_button_bound_in_a_keymap_runs_its_command() {
    let mut lapce = line_comment_bound_to("MouseForward");
    lapce.click_at_with("forward", 550.0, 180.0);
    lapce.settle();
    let outline = lapce.snapshot();
    assert!(
        has_node(&outline, COMMENTED),
        "a forward press runs the command bound to MouseForward; outline:\n{outline}"
    );
}

fn ctrl_and_the_middle_button_bound_in_a_keymap_runs_its_command_only_with_ctrl() {
    let mut lapce = line_comment_bound_to("ctrl+MouseMiddle");
    lapce.click_at_with("middle", 550.0, 180.0);
    lapce.settle();
    let outline = lapce.snapshot();
    assert!(
        !has_node(&outline, COMMENTED),
        "a middle press without ctrl runs nothing bound to ctrl+MouseMiddle; outline:\n{outline}"
    );
    lapce.click_at_holding("middle", &["ctrl"], 550.0, 180.0);
    lapce.settle();
    let outline = lapce.snapshot();
    assert!(
        has_node(&outline, COMMENTED),
        "a middle press with ctrl runs the command; outline:\n{outline}"
    );
}

fn command_shift_7_on_a_german_layout_toggles_a_line_comment() {
    // The host's keymaps decide the binding: toggle_line_comment is meta+/ on macOS, ctrl+/
    // elsewhere.
    let (os, command) = if cfg!(target_os = "macos") {
        ("macos", "meta")
    } else {
        ("linux", "ctrl")
    };
    let mut lapce = Lapce::start(Fixture::new().file("a.rs", "fn main() {}\n"));
    open_confirmed(&mut lapce, "a.rs");
    lapce.focus_editor();
    lapce.press_key("ArrowUp", &[]);
    let value = "MultilineTextInput value=\"// fn main() {}\\n\"";
    lapce.press_physical_key("Digit7", "us", os, &[command, "shift"]);
    lapce.settle();
    let outline = lapce.snapshot();
    assert!(
        !has_node(&outline, value),
        "{command}+shift+7 on a US layout is {command}+&, not {command}+/; outline:\n{outline}"
    );
    lapce.press_physical_key("Digit7", "de", os, &[command, "shift"]);
    lapce.settle();
    let outline = lapce.snapshot();
    assert!(
        has_node(&outline, value),
        "{command}+shift+7 on a German layout is {command}+/, which comments the line; outline:\n{outline}"
    );
}

fn typing_counts_work_and_a_second_read_counts_none() {
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    open_confirmed(&mut lapce, "a.txt");
    lapce.focus_editor();
    lapce.counts();
    lapce.type_text("x");
    lapce.settle();
    let after_typing = lapce.counts();
    for field in ["effect_runs", "restyles", "layouts"] {
        assert!(
            after_typing[field].as_u64().is_some_and(|n| n > 0),
            "{field} after typing: {after_typing}"
        );
    }
    let again = lapce.counts();
    for field in ["effect_runs", "restyles", "layouts", "paints"] {
        assert_eq!(again[field], 0, "{field} on a second read: {again}");
    }
}

fn a_tab_pressed_and_released_as_two_inputs_is_selected() {
    let mut lapce = Lapce::start(three_files());
    open_confirmed(&mut lapce, "a.txt");
    open_confirmed(&mut lapce, "b.txt");
    let (x, y, w, h) = lapce.node_bounds("Tab \"a.txt\"");
    let (x, y) = (x + w / 2.0, y + h / 2.0);
    lapce.pointer_down("primary", x, y);
    lapce.pointer_up("primary", x, y);
    lapce.settle();
    let outline = lapce.snapshot();
    let a = node_line(&outline, "Tab \"a.txt\"");
    let b = node_line(&outline, "Tab \"b.txt\"");
    assert!(
        has_state(&a, "selected") && !has_state(&b, "selected"),
        "a.txt's tab after its press and release: {a} / {b}"
    );
}

fn a_file_changed_and_saved_shows_as_changed_in_the_explorer_status_bar_and_source_control()
 {
    let mut lapce = Lapce::start(
        Fixture::new()
            .file("kept.txt", "kept\n")
            .file("dir/changed.txt", "before\n")
            .git("main", &[]),
    );
    lapce.wait_for("the branch shows main", |o| {
        has_node(o, "Button \"Source Control\" value=\"main\"")
    });
    activate(&mut lapce, "TreeItem \"dir\"");
    open_confirmed(&mut lapce, "changed.txt");
    lapce.focus_editor();
    lapce.type_text("x");
    lapce.press_command_key("s", &[]);
    lapce.wait_for(
        "changed.txt modified, dir contains changes and the branch main*",
        |o| {
            find_node(o, "TreeItem \"changed.txt\"")
                .is_some_and(|row| description_of(row) == Some("modified"))
                && find_node(o, "TreeItem \"dir\"").is_some_and(|row| {
                    description_of(row) == Some("contains changes")
                })
                && has_node(o, "Button \"Source Control\" value=\"main*\"")
        },
    );
    lapce.open_source_control();
    lapce.wait_for("Source Control lists changed.txt as modified", |o| {
        find_node(o, "ListBoxOption \"changed.txt\"")
            .is_some_and(|row| description_of(row) == Some("modified"))
    });
}

/// The frames Lapce paints for a press of `key`.
fn paints_for_key(lapce: &mut Lapce, key: &str) -> u64 {
    lapce.settle();
    lapce.counts();
    lapce.press_key(key, &[]);
    lapce.settle();
    lapce.counts()["paints"].as_u64().unwrap()
}

fn a_completion_marks_the_letters_of_its_label_that_match() {
    use floem::reactive::SignalUpdate;
    use lapce_app::completion::CompletionStatus;
    let lapce = Lapce::start(two_files());
    for (label, filter, marked) in [
        ("(\u{f6}) print", None, vec!["p", "r", "t"]),
        ("(\u{f6}) print", Some("print"), vec!["p", "r", "t"]),
        // What it is found by is not what is shown.
        (" <part.h>", Some("include<part.h>"), vec!["p", "r", "t"]),
        (" shown", Some("part"), vec![]),
    ] {
        let indices = read_first_tab(&lapce, move |tab| {
            let answer = serde_json::from_value(json!([{
                "label": label,
                "filterText": filter,
            }]));
            let completion = tab.common.completion;
            completion.update(|completion| {
                completion.status = CompletionStatus::Started;
                completion.input = "prt".to_string();
                let id = completion.request_id;
                completion.receive(
                    id,
                    "prt",
                    &answer.unwrap(),
                    lapce_rpc::plugin::PluginId::next(),
                );
            });
            let items = completion.try_update(|completion| {
                std::mem::take(&mut completion.filtered_items)
            });
            items.unwrap()[0].indices.clone()
        });
        let letters: Vec<_> =
            indices.iter().map(|&at| label.get(at..at + 1)).collect();
        let marked: Vec<_> = marked.into_iter().map(Some).collect();
        assert_eq!(letters, marked, "{label:?} by {filter:?}");
    }
    // In the place of the label the list can show what a server tells of it.
    let item = |detail: &str| lapce_app::completion::ScoredCompletionItem {
        item: serde_json::from_value(json!({ "label": "add", "detail": detail }))
            .unwrap(),
        plugin_id: lapce_rpc::plugin::PluginId::next(),
        score: 0,
        label_score: 0,
        indices: vec![0, 2],
    };
    let detail = "\u{f6} add()".to_string();
    assert_eq!(item(&detail).shown(true), (detail.clone(), vec![3, 5]));
    assert_eq!(item(&detail).shown(false), ("add".to_string(), vec![0, 2]));
    assert_eq!(item("a sum").shown(true), ("a sum".to_string(), vec![]));
}

fn a_letter_typed_in_the_find_field_is_painted_with_its_matches() {
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\nbeta\n"));
    open_confirmed(&mut lapce, "a.txt");
    lapce.focus_editor();
    lapce.press_command_key("f", &[]);
    for key in ["b", "e"] {
        let paints = paints_for_key(&mut lapce, key);
        assert!(paints > 0, "no frame shows the typed {key}");
    }
    let matches = lapce.with_app(|app| {
        use floem::reactive::{SignalGet, SignalWith};
        let tab = app.active_window_tab().unwrap();
        let editor = tab.main_split.active_editor.get_untracked().unwrap();
        let find = editor.doc().find_result.occurrences;
        find.with_untracked(|found| found.regions().len())
    });
    assert_eq!(matches, 1, "matches of be");
}

/// a.txt of `text`, with the find of `pattern` open and done.
fn searched(text: &str, pattern: &'static str, is_regex: bool) -> Lapce {
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", text));
    open_confirmed(&mut lapce, "a.txt");
    with_first_tab(&mut lapce, move |tab| {
        use floem::reactive::SignalUpdate;
        let find = &tab.common.find;
        find.is_regex.set(is_regex);
        find.set_find(pattern);
    });
    lapce
}

fn put_in_at_the_start(editor: &lapce_app::editor::EditorData, text: &str) {
    use lapce_core::{
        cursor::CursorAffinity, editor::EditType, selection::Selection,
    };
    let start = Selection::caret(0, CursorAffinity::Backward);
    editor
        .doc()
        .do_raw_edit(&[(start, text)], EditType::InsertChars);
}

fn an_edit_during_a_search_is_searched_too() {
    use floem::reactive::{SignalGet, SignalWith};
    let mut lapce = searched("a cat, a dog\n", "cat", false);
    for _ in 0..5 {
        with_first_tab(&mut lapce, |tab| {
            let editor = tab.main_split.active_editor.get_untracked().unwrap();
            let doc = editor.doc();
            doc.find_result.reset();
            doc.update_find();
            put_in_at_the_start(&editor, "cat, ");
        });
    }
    let (found, text) = read_first_tab(&lapce, |tab| {
        let editor = tab.main_split.active_editor.get_untracked().unwrap();
        let doc = editor.doc();
        let found = doc
            .find_result
            .occurrences
            .with_untracked(|found| found.regions().len());
        (found, doc.buffer.with_untracked(|b| b.to_string()))
    });
    assert_eq!(found, 6, "{text}");
}

fn replace_all_goes_by_the_text_as_it_is() {
    use floem::reactive::SignalGet;
    let mut lapce = searched("a cat, a dog, a cat\n", "cat", false);
    with_first_tab(&mut lapce, |tab| {
        let editor = tab.main_split.active_editor.get_untracked().unwrap();
        put_in_at_the_start(&editor, "cat, ");
        editor.replace_all("cow");
    });
    assert_eq!(active_editor_text(&lapce), "cow, a cow, a dog, a cow\n");
}

fn replace_all_of_spaces_joins_no_lines() {
    use floem::reactive::SignalGet;
    let mut lapce = searched("a b\n\tc \n", "\\s", true);
    with_first_tab(&mut lapce, |tab| {
        let editor = tab.main_split.active_editor.get_untracked().unwrap();
        editor.replace_all("-");
    });
    assert_eq!(active_editor_text(&lapce), "a-b\n-c-\n");
}

fn switched_find(is_regex: bool) {
    use floem::reactive::{SignalGet, SignalUpdate, SignalWith};
    use floem_rope::find::CaseMatching;
    let mut lapce = searched("cat Cat cats Cats\n", "Cat", is_regex);
    let mut found = Vec::new();
    for (case, whole) in [
        (CaseMatching::CaseInsensitive, false),
        (CaseMatching::Exact, false),
        (CaseMatching::Exact, true),
        (CaseMatching::CaseInsensitive, true),
    ] {
        with_first_tab(&mut lapce, move |tab| {
            tab.common.find.case_matching.set(case);
            tab.common.find.whole_words.set(whole);
        });
        found.push(read_first_tab(&lapce, |tab| {
            let editor = tab.main_split.active_editor.get_untracked().unwrap();
            let found = editor.doc().find_result.occurrences;
            found.with_untracked(|found| found.regions().len())
        }));
    }
    assert_eq!(found, [4, 2, 1, 2], "regex {is_regex}");
}

fn a_switch_of_the_find_acts_on_the_search_that_stands() {
    switched_find(false);
}

fn a_switch_of_the_find_acts_on_a_regex_that_stands() {
    switched_find(true);
}

/// Where the caret is, from the start of the text, after Next (`true`) and Previous.
fn places_searched(lapce: &mut Lapce, goes: &[bool]) -> Vec<usize> {
    use floem::reactive::{SignalGet, SignalUpdate, SignalWith};
    use lapce_app::{
        command::{CommandKind, LapceCommand},
        keypress::KeyPressFocus,
    };
    use lapce_core::{command::FocusCommand, cursor::CursorAffinity};
    with_first_tab(lapce, |tab| {
        let editor = tab.main_split.active_editor.get_untracked().unwrap();
        editor.cursor().update(|cursor| {
            cursor.set_offset(0, CursorAffinity::Backward, false, false)
        });
    });
    let mut places = Vec::new();
    for forward in goes.iter().copied() {
        with_first_tab(lapce, move |tab| {
            let editor = tab.main_split.active_editor.get_untracked().unwrap();
            let kind = CommandKind::Focus(match forward {
                true => FocusCommand::SearchForward,
                false => FocusCommand::SearchBackward,
            });
            let command = LapceCommand { kind, data: None };
            editor.run_command(&command, None, Default::default());
        });
        places.push(read_first_tab(lapce, |tab| {
            let editor = tab.main_split.active_editor.get_untracked().unwrap();
            editor.cursor().with_untracked(|cursor| cursor.offset())
        }));
    }
    places
}

fn the_next_match_is_gone_to_past_letters_that_are_one() {
    let family = "\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467}";
    let mut lapce = searched(&format!("a{family}b\n"), ".", true);
    let places = places_searched(&mut lapce, &[true, true, true, false, false]);
    let b = 1 + family.len();
    assert_eq!(places, [1, b, 0, b, 1]);
}

fn next_stays(text: &str, find: &'static str) {
    let mut lapce = searched(text, find, false);
    let places = places_searched(&mut lapce, &[true, true, true]);
    let letter = text.find(find).unwrap();
    assert!(0 < places[0] && places[0] <= letter, "{places:?}");
    assert_eq!(places, [places[0]; 3]);
}

fn next_stays_at_an_emoji_with_the_last_match() {
    let family = "\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467}";
    next_stays(&format!("a {family} b\n"), "\u{1f469}");
}

fn next_stays_at_a_letter_whose_accent_is_the_last_match() {
    next_stays("a cafe\u{301}\n", "\u{301}");
}

fn each_end_of_a_line_is_gone_to() {
    let mut lapce = searched("ab\n\ncd\nef", "$", true);
    let goes = [true, true, true, true, true, false, false];
    let places = places_searched(&mut lapce, &goes);
    assert_eq!(places, [2, 3, 6, 9, 2, 9, 6]);
}

fn a_match_of_nothing_is_replaced_and_gone_past() {
    use floem::reactive::{SignalGet, SignalUpdate};
    use lapce_core::cursor::CursorAffinity;
    let mut lapce = searched("aéx", "x*", true);
    with_first_tab(&mut lapce, |tab| {
        let editor = tab.main_split.active_editor.get_untracked().unwrap();
        editor.cursor().update(|cursor| {
            cursor.set_offset(0, CursorAffinity::Backward, false, false)
        });
    });
    for expected in ["-aéx", "-a-éx", "-a-é-"] {
        with_first_tab(&mut lapce, |tab| {
            let editor = tab.main_split.active_editor.get_untracked().unwrap();
            editor.replace_next("-");
        });
        assert_eq!(active_editor_text(&lapce), expected);
    }
}

fn the_on_screen_find_goes_to_a_word_after_letters_beyond_ascii() {
    use floem::reactive::{SignalGet, SignalWith};
    use lapce_app::{
        command::{CommandKind, LapceCommand},
        keypress::KeyPressFocus,
    };
    use lapce_core::command::FocusCommand;
    let text = "中文 e\u{301}t é cat, 👨\u{200d}👩\u{200d}👧\n";
    let fixture = Fixture::new().settings("[core]\nmodal = true\n");
    let mut lapce = Lapce::start(fixture.file("a.txt", text));
    open_confirmed(&mut lapce, "a.txt");
    lapce.focus_editor();
    with_first_tab(&mut lapce, |tab| {
        let editor = tab.main_split.active_editor.get_untracked().unwrap();
        let kind = CommandKind::Focus(FocusCommand::OnScreenFind);
        let command = LapceCommand { kind, data: None };
        editor.run_command(&command, None, Default::default());
    });
    lapce.type_text("cat");
    lapce.settle();
    let (caret, found) = read_first_tab(&lapce, |tab| {
        let editor = tab.main_split.active_editor.get_untracked().unwrap();
        let caret = editor.cursor().with_untracked(|cursor| cursor.offset());
        let found = editor.on_screen_find.with_untracked(|find| {
            let regions = find.regions.iter();
            regions.map(|r| (r.min(), r.max())).collect::<Vec<_>>()
        });
        (caret, found)
    });
    let at = text.find("cat").unwrap();
    assert_eq!((caret, found), (at, vec![(at, at + 3)]));
}

fn each_match_of_nothing_is_replaced() {
    use floem::reactive::SignalGet;
    let mut lapce = searched("aéx中", "x*", true);
    with_first_tab(&mut lapce, |tab| {
        let editor = tab.main_split.active_editor.get_untracked().unwrap();
        editor.replace_all("-");
    });
    assert_eq!(active_editor_text(&lapce), "-a-é-中-");
}

fn a_letter_that_leaves_the_palette_empty_is_painted() {
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    lapce.settle();
    lapce.press_command_key("p", &[]);
    lapce.settle();
    lapce.type_text("qqq");
    let paints = paints_for_key(&mut lapce, "q");
    assert!(paints > 0, "no frame shows the typed q");
}

fn go_to_location_from_the_palette_confirms_a_preview_tab() {
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    lapce.settle();
    lapce.click_node("Label value=\"a.txt\"");
    lapce.settle();
    let a = node_line(&lapce.snapshot(), "Tab \"a.txt\"");
    assert_eq!(description_of(&a), Some("preview"), "{a}");
    lapce.focus_editor();
    lapce.run_command("Go to Location");
    let a = node_line(&lapce.snapshot(), "Tab \"a.txt\"");
    assert_eq!(description_of(&a), None, "a.txt is confirmed: {a}");
}

/// b.txt's text is there when the editor is given it, and a.txt's comes later.
fn an_editor_given_another_file_ignores_the_place_in_the_one_before() {
    use floem::reactive::SignalGet;
    let mut lapce = Lapce::start(
        Fixture::new()
            .file("a.txt", "one\ntwo\nthree\n")
            .file("b.txt", "alpha\nbeta\ngamma\n"),
    );
    open_confirmed(&mut lapce, "b.txt");
    let workspace = lapce.fixture.workspace().to_path_buf();
    lapce.with_app(move |app| {
        let tab = app.active_window_tab().unwrap();
        let editor = tab.palette.preview_editor.clone();
        for (name, line, loaded) in [("a.txt", 2, false), ("b.txt", 1, true)] {
            let path = workspace.join(name);
            let (doc, _) = tab.main_split.get_doc(path.clone(), None);
            assert_eq!(doc.loaded(), loaded, "{name}");
            editor.update_doc(doc);
            editor.go_to_location(
                lapce_app::editor::location::EditorLocation {
                    path,
                    position: Some(
                        lapce_app::editor::location::EditorPosition::Line(line),
                    ),
                    scroll_offset: None,
                    ignore_unconfirmed: false,
                    same_editor_tab: false,
                },
                None,
            );
        }
    });
    lapce.settle();
    let offset = lapce.with_app(|app| {
        let tab = app.active_window_tab().unwrap();
        tab.palette.preview_editor.cursor().get_untracked().offset()
    });
    assert_eq!(offset, "alpha\n".len(), "the start of b.txt's second line");
}

fn a_rename_edits_every_file_it_opens() {
    rename_in_three_files(Fixture::new());
}

/// Its edits come with no position, as to a file that is there already.
fn a_rename_edits_the_file_that_one_is_in() {
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "old a\n"));
    open_confirmed(&mut lapce, "a.txt");
    rename_in(&mut lapce, &["a.txt"]);
    assert_eq!(lapce.document_text("a.txt").as_deref(), Some("new a\n"));
}

fn a_rename_edits_every_file_it_opens_with_tabs_off() {
    rename_in_three_files(Fixture::new().settings("[editor]\nshow-tab = false\n"));
}

/// None of the files is open when the language server's edit comes.
fn rename_in_three_files(fixture: Fixture) {
    use floem::reactive::{SignalGet, SignalWith};
    let mut lapce = Lapce::start(
        fixture
            .file("a.txt", "old a\n")
            .file("b.txt", "old b\n")
            .file("c.txt", "old c\n"),
    );
    rename_in(&mut lapce, &["a.txt", "b.txt", "c.txt"]);
    let mut texts = lapce.with_app(|app| {
        let docs = app.active_window_tab().unwrap().main_split.docs;
        docs.get_untracked()
            .values()
            .map(|doc| doc.buffer.with_untracked(|b| b.to_string()))
            .collect::<Vec<_>>()
    });
    texts.sort();
    assert_eq!(texts, ["new a\n", "new b\n", "new c\n"]);
}

/// As the edit of a language server, all of it before anything else happens.
fn rename_in(lapce: &mut Lapce, names: &'static [&'static str]) {
    lapce.settle();
    let workspace = lapce.fixture.workspace().to_path_buf();
    lapce.with_app(move |app| {
        let start = lsp_types::Position::new(0, 0);
        let end = lsp_types::Position::new(0, 3);
        let edit = lsp_types::TextEdit {
            range: lsp_types::Range::new(start, end),
            new_text: "new".to_string(),
        };
        let url =
            |name| lsp_types::Url::from_file_path(workspace.join(name)).unwrap();
        let changes = names.iter().map(|name| (url(*name), vec![edit.clone()]));
        let edit = lsp_types::WorkspaceEdit {
            changes: Some(changes.collect()),
            ..Default::default()
        };
        let main_split = &app.active_window_tab().unwrap().main_split;
        floem::reactive::Effect::batch(|| main_split.apply_workspace_edit(&edit));
    });
    lapce.settle();
}

const RUN_TOML: &str = "[[configs]]\nname = \"git\"\nprogram = \"git\"\n\
                        args = [\"--version\"]\n";

fn run_and_debug_waits_for_the_text_of_run_toml() {
    let mut lapce = Lapce::start(Fixture::new().file(".lapce/run.toml", RUN_TOML));
    lapce.settle();
    let path = lapce.fixture.workspace().join(".lapce").join("run.toml");
    lapce.with_app(move |app| {
        let tab = app.active_window_tab().unwrap();
        let (doc, _) = tab.main_split.get_doc(path, None);
        assert!(!doc.loaded());
        tab.palette
            .run(lapce_app::palette::kind::PaletteKind::RunAndDebug);
    });
    lapce.settle();
    let outline = lapce.snapshot();
    assert!(has_node(&outline, "ListBoxOption \"Run git\""), "{outline}");
    assert!(!has_node(&outline, "Tab \"run.toml\""), "{outline}");
}

fn a_late_run_toml_leaves_another_palettes_items() {
    line_endings_open_right_after(
        lapce_app::palette::kind::PaletteKind::RunAndDebug,
        "Run git",
    );
}

fn late_files_leave_another_palettes_items() {
    line_endings_open_right_after(
        lapce_app::palette::kind::PaletteKind::File,
        "run.toml",
    );
}

fn line_endings_open_right_after(
    first: lapce_app::palette::kind::PaletteKind,
    item_of_first: &str,
) {
    use lapce_app::palette::kind::PaletteKind;
    let mut lapce = Lapce::start(Fixture::new().file(".lapce/run.toml", RUN_TOML));
    lapce.settle();
    lapce.with_app(move |app| {
        let palette = &app.active_window_tab().unwrap().palette;
        // Each in a batch, as a command runs.
        for kind in [first, PaletteKind::LineEnding] {
            floem::reactive::Effect::batch(|| palette.run(kind));
        }
    });
    lapce.settle();
    let outline = lapce.snapshot();
    assert!(has_node(&outline, "ListBoxOption \"CRLF\""), "{outline}");
    let of_first = format!("ListBoxOption \"{item_of_first}");
    assert!(!has_node(&outline, &of_first), "{outline}");
}

/// The files can come after a letter that was typed for them, while the commands still show.
fn the_palette_shows_items_that_come_after_its_input_and_opens_what_it_shows() {
    use floem::reactive::SignalUpdate;
    use lapce_app::palette::item::{PaletteItem, PaletteItemContent};
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    lapce.settle();
    lapce.press_command_key("p", &["shift"]);
    lapce.settle();
    lapce.type_text("a");
    lapce.settle();
    let commands = lapce.snapshot();
    assert!(has_node(&commands, "ListBoxOption"), "{commands}");
    let full_path = lapce.fixture.workspace().join("a.txt");
    read_first_tab(&lapce, move |tab| {
        let content = PaletteItemContent::File {
            path: "a.txt".into(),
            full_path,
        };
        let item = PaletteItem {
            content,
            filter_text: "a.txt".to_string(),
            score: 0,
            indices: Vec::new(),
        };
        tab.palette.items.set(im::vector![item]);
    });
    lapce.settle();
    let outline = lapce.snapshot();
    let rows: Vec<&str> = nodes(&outline)
        .filter(|node| node.starts_with("ListBoxOption"))
        .collect();
    assert!(
        rows.len() == 1 && rows[0].starts_with("ListBoxOption \"a.txt\""),
        "{rows:?}"
    );
    lapce.press_key("Enter", &[]);
    lapce.settle();
    let outline = lapce.snapshot();
    assert!(has_node(&outline, "Tab \"a.txt\""), "{outline}");
}

fn a_restarted_run_asks_for_run_toml_and_waits() {
    restart_with_a_changed_run_toml(false);
}

fn a_restarted_run_waits_for_a_run_toml_that_is_loading() {
    restart_with_a_changed_run_toml(true);
}

/// As a tab that a restart brings back asks for its text.
fn a_request_right_after_the_start_finds_the_workspace() {
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    let path = lapce.fixture.workspace().join("a.txt");
    let (sender, answers) = std::sync::mpsc::channel();
    with_first_tab(&mut lapce, move |tab| {
        let scope = tab.scope.create_child();
        for _ in 0..20 {
            let proxy = lapce_app::proxy::new_proxy(
                scope,
                tab.workspace.clone(),
                Vec::new(),
                Vec::new(),
                Default::default(),
                std::sync::mpsc::channel().0,
            );
            let sender = sender.clone();
            proxy.proxy_rpc.get_buffer_head(
                path.clone(),
                "head".into(),
                move |answer| {
                    sender.send(answer).unwrap();
                },
            );
        }
        // Nothing applies what these proxies tell, and a settle would wait for it.
        scope.dispose();
    });
    for _ in 0..20 {
        let answer = answers.recv_timeout(Duration::from_secs(20)).unwrap();
        // Without a workspace it is an error.
        assert!(answer.is_ok(), "{answer:?}");
    }
}

fn restart_with_a_changed_run_toml(loading: bool) {
    use floem::reactive::SignalGet;
    use lapce_app::debug::RunDebugConfigs;
    let args = |lapce: &Lapce| {
        lapce.with_app(|app| {
            let tab = app.active_window_tab().unwrap();
            let runs = tab.terminal.run_debug_process(false);
            runs.into_iter()
                .map(|(_, run)| run.config.args.unwrap())
                .collect::<Vec<_>>()
        })
    };
    let mut lapce = Lapce::start(Fixture::new().file(".lapce/run.toml", RUN_TOML));
    lapce.settle();
    let path = lapce.fixture.workspace().join(".lapce").join("run.toml");
    lapce.with_app(|app| {
        let configs: RunDebugConfigs =
            toml::from_str(&RUN_TOML.replace("--version", "--help")).unwrap();
        let config = configs.configs[0].clone();
        let tab = app.active_window_tab().unwrap();
        tab.common.internal_command.send(
            lapce_app::command::InternalCommand::RunAndDebug {
                mode: lapce_app::debug::RunDebugMode::Run,
                config,
            },
        );
    });
    lapce.settle();
    assert_eq!(args(&lapce), [["--help"]]);
    lapce.with_app(move |app| {
        let tab = app.active_window_tab().unwrap();
        if loading {
            let (doc, _) = tab.main_split.get_doc(path, None);
            assert!(!doc.loaded());
        }
        let term_id = tab.terminal.debug.active_term.get_untracked().unwrap();
        assert_eq!(tab.terminal.restart_run_debug(term_id), Some(false));
    });
    lapce.settle();
    assert_eq!(args(&lapce), [["--version"]]);
}

fn a_german_dead_circumflex_in_normal_mode_moves_to_the_first_non_blank() {
    let mut lapce = Lapce::start(
        Fixture::new()
            .file("a.txt", "    abc\n")
            .settings("[core]\nmodal = true\n"),
    );
    open_confirmed(&mut lapce, "a.txt");
    lapce.focus_editor();
    lapce.press_key("Escape", &[]);
    lapce.press_key("ArrowUp", &[]);
    lapce.press_physical_key("Backquote", "de", "linux", &[]);
    lapce.press_physical_key("KeyX", "de", "linux", &[]);
    lapce.settle();
    let outline = lapce.snapshot();
    assert!(
        has_node(&outline, "MultilineTextInput value=\"    bc\\n\""),
        "dead ^ then x deletes the first non-blank character; outline:\n{outline}"
    );
}

fn the_palette_shows_command_keys_as_this_os_labels_them() {
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    lapce.settle();
    let rows = if cfg!(target_os = "macos") {
        [
            ("Toggle Line Comment", "⌘/"),
            ("Toggle File Explorer Focus", "⇧⌘E"),
        ]
    } else {
        [
            ("Toggle Line Comment", "Ctrl+/"),
            ("Toggle File Explorer Focus", "Ctrl+Shift+E"),
        ]
    };
    lapce.press_command_key("p", &["shift"]);
    lapce.settle();
    for (command, label) in rows {
        let query = command.to_lowercase();
        lapce.type_keys(&query);
        let row = format!("ListBoxOption \"{command}\"");
        let outline = lapce.wait_for(&format!("the palette lists {command}"), |o| {
            has_node(o, &row)
        });
        let labels: Vec<String> = subtree(&outline, &row)
            .unwrap_or_else(|| panic!("no {row}; outline:\n{outline}"))
            .into_iter()
            .filter(|node| node.starts_with("Label value="))
            .map(str::to_string)
            .collect();
        assert!(
            labels
                .iter()
                .any(|node| node.starts_with(&format!("Label value=\"{label}\""))),
            "{command}'s key label is {label}: {labels:?}"
        );
        for _ in query.chars() {
            lapce.press_key("Backspace", &[]);
        }
    }
}

fn status_counts(outline: &str) -> (Option<&str>, Option<&str>) {
    let value = |name: &str| {
        find_node(outline, &format!("Label \"{name}\" value=\""))
            .and_then(|node| node.split("value=\"").nth(1)?.split('"').next())
    };
    (value("Errors"), value("Warnings"))
}

fn a_scripted_servers_diagnostics_reach_the_status_bar_and_a_change_clears_them() {
    use crate::language_server::{Script, diagnostic};
    let mut lapce = Lapce::start(
        Fixture::new()
            .file("a.txt", "alpha\nbeta\n")
            .language_server(
                Script::new()
                    .on_open(vec![
                        diagnostic(0, 5, 1, "an error"),
                        diagnostic(1, 4, 2, "a warning"),
                    ])
                    .on_change(vec![]),
            ),
    );
    open_confirmed(&mut lapce, "a.txt");
    lapce.wait_for("one error and one warning", |o| {
        status_counts(o) == (Some("1"), Some("1"))
    });
    lapce.focus_editor();
    lapce.type_text("x");
    lapce.wait_for("the change clears both", |o| {
        status_counts(o) == (Some("0"), Some("0"))
    });
}

/// What the scripted server has been told of a.txt since it was opened: each change with the text
/// then, and each save with the text if it was sent.
fn told_of_changes(fixture: &Fixture) -> Vec<(&'static str, Option<String>)> {
    let of = |m: &serde_json::Value| {
        let params = &m["params"];
        let (what, text) = match m["method"].as_str()? {
            "textDocument/didChange" => {
                ("change", &params["contentChanges"][0]["text"])
            }
            "textDocument/didSave" => ("save", &params["text"]),
            _ => return None,
        };
        Some((what, text.as_str().map(str::to_string)))
    };
    fixture.server_received().iter().filter_map(of).collect()
}

fn wait_told(lapce: &mut Lapce, expected: &[(&'static str, Option<&str>)]) {
    let expected: Vec<_> = expected
        .iter()
        .map(|(what, text)| (*what, text.map(str::to_string)))
        .collect();
    let fixture = lapce.fixture.clone();
    let count = expected.len();
    lapce.wait_until("the server is told", move || {
        told_of_changes(&fixture).len() >= count
    });
    assert_eq!(told_of_changes(&lapce.fixture), expected);
}

fn another_programs_text_is_told_to_a_server_as_saved() {
    use crate::language_server::Script;
    let mut lapce = with_a_server(
        Fixture::new().file("a.txt", "alpha\n"),
        Script::new().wants_saves(true),
    );
    open_confirmed(&mut lapce, "a.txt");
    // A write in place has the file empty for a moment, and that can be told as well.
    let replace = |lapce: &Lapce, text: &str| {
        write_on_disk(lapce, "new.txt", text);
        let folder = lapce.fixture.workspace();
        std::fs::rename(folder.join("new.txt"), folder.join("a.txt")).unwrap();
    };
    replace(&lapce, "one\n");
    let mut told = vec![("change", Some("one\n")), ("save", Some("one\n"))];
    wait_told(&mut lapce, &told);
    // The same text once more is no change.
    replace(&lapce, "one\n");
    replace(&lapce, "two\n");
    told.extend([("change", Some("two\n")), ("save", Some("two\n"))]);
    wait_told(&mut lapce, &told);
    // A file with unsaved text keeps it.
    type_unsaved(&mut lapce, "x");
    replace(&lapce, "three\n");
    wait_marked(&mut lapce, "a.txt");
    type_unsaved(&mut lapce, "y");
    told.extend([("change", Some("xtwo\n")), ("change", Some("yxtwo\n"))]);
    wait_told(&mut lapce, &told);
    save_and_answer(&mut lapce, "a.txt", "Use the disk's text");
    told.extend([("change", Some("three\n")), ("save", Some("three\n"))]);
    wait_told(&mut lapce, &told);
}

fn a_server_that_asks_for_saves_while_it_runs_is_told_of_them() {
    let mut lapce = with_a_server(
        Fixture::new().file("a.txt", "alpha\n"),
        crate::language_server::Script::new().registers_saves(),
    );
    let fixture = lapce.fixture.clone();
    lapce.wait_until("Lapce has answered the server", move || {
        let received = fixture.server_received();
        received
            .iter()
            .any(|m| m["id"] == 1 && m["method"].is_null())
    });
    open_confirmed(&mut lapce, "a.txt");
    let wait_saves = |lapce: &mut Lapce, count| {
        let fixture = lapce.fixture.clone();
        lapce.wait_until("the server is told of the save", move || {
            let told = told_of_changes(&fixture);
            let saves = told.iter().filter(|(what, _)| *what == "save");
            saves.count() == count
        });
    };
    type_and_save(&mut lapce, "a.txt", "x");
    wait_saves(&mut lapce, 1);
    write_from_outside(&mut lapce, "a.txt", "one\n");
    wait_saves(&mut lapce, 2);
}

fn a_server_that_wants_no_saves_is_told_of_none() {
    let mut lapce = with_a_server(
        Fixture::new().file("a.txt", "alpha\n"),
        crate::language_server::Script::new(),
    );
    open_confirmed(&mut lapce, "a.txt");
    write_from_outside(&mut lapce, "a.txt", "one\n");
    write_from_outside(&mut lapce, "a.txt", "two\n");
    wait_told(
        &mut lapce,
        &[("change", Some("one\n")), ("change", Some("two\n"))],
    );
}

/// Types `z` and waits until the scripted server has been asked for completion and Lapce has
/// handled its answer.
fn type_z_for_completion(lapce: &mut Lapce) {
    let asked = |fixture: &Fixture| {
        fixture
            .server_received()
            .iter()
            .filter(|m| m["method"] == "textDocument/completion")
            .count()
    };
    // A server that has not started yet is asked for nothing.
    let fixture = lapce.fixture.clone();
    lapce.wait_until("the server has the file", move || {
        let received = fixture.server_received();
        received
            .iter()
            .any(|m| m["method"] == "textDocument/didOpen")
    });
    let before = asked(&lapce.fixture);
    lapce.type_keys("z");
    let fixture = lapce.fixture.clone();
    lapce.wait_until("the server is asked for completion", move || {
        asked(&fixture) > before
    });
    lapce.settle();
}

/// Types `z` before the server is ready, does `then`, and has the server start.
fn type_before_the_server_is_ready(then: impl FnOnce(&mut Lapce)) -> Lapce {
    use crate::language_server::Script;
    let script = Script::new()
        .completion("zero", "zero_inserted")
        .inline_completion("ebra")
        .starts_on_signal();
    let mut lapce = with_inline_completions(script);
    lapce.wait_until_app("the server is asked to start", |lapce| {
        lapce.fixture.server_received().len() == 1
    });
    lapce.type_keys("z");
    lapce.settle();
    then(&mut lapce);
    lapce.fixture.signal_server();
    let fixture = lapce.fixture.clone();
    lapce.wait_until("the server has the file", move || {
        let received = fixture.server_received();
        received
            .iter()
            .any(|m| m["method"] == "textDocument/didOpen")
    });
    lapce
}

fn wait_for_completions(lapce: &mut Lapce) {
    use floem::reactive::SignalWith;
    lapce.wait_until_app("the completion is there", |lapce| {
        with_active_editor(lapce, |editor| {
            let completion = editor.common.completion;
            completion.with_untracked(|c| !c.filtered_items.is_empty())
        })
    });
}

/// Before that it says that it cannot answer.
fn wait_till_the_server_has_a_file(lapce: &mut Lapce) {
    let fixture = lapce.fixture.clone();
    lapce.wait_until("the server has the file", || {
        let all = fixture.server_received();
        all.iter().any(|m| m["method"] == "textDocument/didOpen")
    });
}

fn ctrl_space_asks_for_completions_at_the_caret() {
    use crate::language_server::Script;
    let script = Script::new()
        .completion("zero", "zero_inserted")
        .completion("alphabet", "alphabet");
    let fixture = Fixture::new().file("a.txt", "alpha\n");
    let mut lapce = Lapce::start(fixture.language_server(script));
    open_confirmed(&mut lapce, "a.txt");
    wait_till_the_server_has_a_file(&mut lapce);
    lapce.focus_editor();
    let labels = |lapce: &Lapce| {
        use floem::reactive::SignalWith;
        with_active_editor(lapce, |editor| {
            let completion = editor.common.completion;
            completion.with_untracked(|c| {
                let items = c.filtered_items.iter();
                items.map(|i| i.item.label.clone()).collect::<Vec<_>>()
            })
        })
    };
    // Where no word is.
    assert!(labels(&lapce).is_empty());
    lapce.press_key("Space", &["ctrl"]);
    wait_for_completions(&mut lapce);
    assert_eq!(labels(&lapce).len(), 2);
    lapce.press_key("Escape", &[]);
    lapce.settle();
    // At the end of a word.
    lapce.press_key("ArrowUp", &[]);
    lapce.press_key("End", &[]);
    lapce.settle();
    assert!(labels(&lapce).is_empty());
    lapce.press_command_key("i", &[]);
    wait_for_completions(&mut lapce);
    assert_eq!(labels(&lapce), ["alphabet"]);
    lapce.press_key("Enter", &[]);
    lapce.settle();
    assert_eq!(active_editor_text(&lapce), "alphabet\n");
}

fn ctrl_space_asks_again_after_an_answer_without_items() {
    use crate::language_server::Script;
    let script = Script::new()
        .completion("zero", "zero_inserted")
        .first_completion_is_empty();
    let fixture = Fixture::new().file("a.txt", "alpha\n");
    let mut lapce = Lapce::start(fixture.language_server(script));
    open_confirmed(&mut lapce, "a.txt");
    wait_till_the_server_has_a_file(&mut lapce);
    lapce.focus_editor();
    let fixture = lapce.fixture.clone();
    lapce.press_key("Space", &["ctrl"]);
    lapce.wait_until("the server is asked", move || {
        let received = fixture.server_received();
        let of = |m: &serde_json::Value| m["method"] == "textDocument/completion";
        received.iter().any(of)
    });
    lapce.settle();
    lapce.press_key("Space", &["ctrl"]);
    wait_for_completions(&mut lapce);
}

fn a_server_that_is_ready_after_a_letter_is_asked_for_its_completion() {
    let mut lapce = type_before_the_server_is_ready(|_| {});
    wait_for_inline_completion(&lapce, "ebra", (1, 1));
    wait_for_completions(&mut lapce);
    lapce.press_key("Enter", &[]);
    lapce.settle();
    assert_eq!(active_editor_text(&lapce), "alpha\nzero_inserted");
}

fn a_server_that_is_ready_after_the_caret_has_left_is_asked_nothing() {
    let mut lapce = type_before_the_server_is_ready(|lapce| {
        lapce.press_key("ArrowUp", &[]);
    });
    lapce.settle();
    let received = lapce.fixture.server_received();
    let asked: Vec<_> = received.iter().map(|m| m["method"].to_string()).collect();
    let completions = asked.iter().filter(|m| m.contains("ompletion"));
    assert_eq!(completions.count(), 0, "{asked:?}");
}

/// Types `z` with a server that answers and another that is not ready, does `then`, and has the
/// other start. Claims that this one is not asked `of`.
fn answers_stay_as_another_server_starts(
    answers: crate::language_server::Script,
    of: &str,
    then: impl FnOnce(&mut Lapce),
) -> Lapce {
    use crate::language_server::Script;
    let late = Script::new().inline_completion("eta").starts_on_signal();
    let fixture = Fixture::new()
        .file("a.txt", "alpha\n")
        .language_server_named("answers", answers)
        .language_server(late);
    let mut lapce = Lapce::start(fixture);
    open_confirmed(&mut lapce, "a.txt");
    lapce.focus_editor();
    lapce.wait_until_app("the late server is asked to start", |lapce| {
        lapce.fixture.server_received().len() == 1
    });
    lapce.type_keys("z");
    then(&mut lapce);
    lapce.fixture.signal_server();
    let fixture = lapce.fixture.clone();
    lapce.wait_until("the late server has the file", move || {
        let received = fixture.server_received();
        received
            .iter()
            .any(|m| m["method"] == "textDocument/didOpen")
    });
    lapce.settle();
    let received = lapce.fixture.server_received();
    let asked: Vec<_> = received.iter().map(|m| m["method"].to_string()).collect();
    assert!(!asked.iter().any(|method| method.contains(of)), "{asked:?}");
    lapce
}

fn a_list_of_completions_stays_as_another_server_starts() {
    let answers = crate::language_server::Script::new()
        .completion("zero", "zero_inserted")
        .completion("zebra", "zebra_inserted")
        .inline_completion("ebra");
    let of = "textDocument/completion";
    let mut lapce = answers_stay_as_another_server_starts(answers, of, |lapce| {
        wait_for_completions(lapce);
        wait_for_inline_completion(lapce, "ebra", (1, 1));
        lapce.press_key("ArrowDown", &[]);
        lapce.settle();
    });
    lapce.press_key("Enter", &[]);
    lapce.settle();
    assert_eq!(active_editor_text(&lapce), "alpha\nzebra_inserted");
}

fn an_inline_completion_stays_as_another_server_starts() {
    use floem::reactive::SignalUpdate;
    let answers = crate::language_server::Script::new().inline_completion("ebra");
    let of = "textDocument/inlineCompletion";
    let lapce = answers_stay_as_another_server_starts(answers, of, |lapce| {
        wait_for_inline_completion(lapce, "ebra", (1, 1));
        with_active_editor(lapce, |editor| {
            editor.common.inline_completion.update(|completion| {
                let mut second = completion.items[0].clone();
                second.insert_text = "one".to_string();
                completion.items.push_back(second);
            })
        });
        lapce.press_key("]", &["alt"]);
        wait_for_inline_completion(lapce, "one", (1, 1));
    });
    let shown = Some(("one".to_string(), (1, 1)));
    assert_eq!(inline_completion(&lapce), shown);
}

/// A server may offer more to one who asks for it than to one who types.
fn an_inline_completion_asked_for_by_key_is_asked_for_so_once_the_server_is_ready() {
    let lapce = type_before_the_server_is_ready(|lapce| {
        lapce.press_key("ArrowUp", &[]);
        lapce.press_key("\\", &["alt"]);
        lapce.settle();
    });
    let fixture = lapce.fixture.clone();
    let asked = move || {
        let received = fixture.server_received();
        let asked =
            |m: &&serde_json::Value| m["method"] == "textDocument/inlineCompletion";
        received.iter().find(asked).cloned()
    };
    poll("the server is asked", || asked().is_some());
    let invoked = 1;
    assert_eq!(
        asked().unwrap()["params"]["context"]["triggerKind"],
        invoked
    );
}

fn a_scripted_servers_completion_opens_on_typing_and_inserts_the_accepted_item() {
    use crate::language_server::Script;
    let mut lapce = Lapce::start(
        Fixture::new().file("a.txt", "alpha\n").language_server(
            Script::new()
                .completion("zero", "zero_inserted")
                .completion("zebra", "zebra_inserted"),
        ),
    );
    open_confirmed(&mut lapce, "a.txt");
    lapce.focus_editor();
    type_z_for_completion(&mut lapce);
    lapce.press_key("Enter", &[]);
    lapce.settle();
    let first = "MultilineTextInput value=\"alpha\\nzero_inserted\"";
    let outline = lapce.snapshot();
    assert!(
        has_node(&outline, first),
        "Enter accepts the first item, zero; outline:\n{outline}"
    );
    lapce.press_key("Enter", &[]);
    type_z_for_completion(&mut lapce);
    lapce.press_key("ArrowDown", &[]);
    lapce.press_key("Enter", &[]);
    lapce.settle();
    let both = "MultilineTextInput value=\"alpha\\nzero_inserted\\nzebra_inserted\"";
    let outline = lapce.snapshot();
    assert!(
        has_node(&outline, both),
        "ArrowDown then Enter accepts the second item, zebra; outline:\n{outline}"
    );
}

/// `a.txt`, which reads "alpha" and an empty line, with the caret on that line.
fn with_inline_completions(script: crate::language_server::Script) -> Lapce {
    let fixture = Fixture::new().file("a.txt", "alpha\n");
    let mut lapce = Lapce::start(fixture.language_server(script));
    open_confirmed(&mut lapce, "a.txt");
    lapce.focus_editor();
    lapce
}

/// Types `letter` and waits until the server is asked for an inline completion there.
fn type_for_inline_completion(lapce: &mut Lapce, letter: &str) {
    let asked = |fixture: &Fixture| {
        let received = fixture.server_received();
        let of_inline =
            |m: &&serde_json::Value| m["method"] == "textDocument/inlineCompletion";
        received.iter().filter(of_inline).count()
    };
    let before = asked(&lapce.fixture);
    lapce.type_keys(letter);
    // Lapce does not settle while the server holds an answer back.
    poll("the server is asked for an inline completion", || {
        asked(&lapce.fixture) > before
    });
}

#[track_caller]
fn poll(what: &str, done: impl Fn() -> bool) {
    let until = std::time::Instant::now() + Duration::from_secs(20);
    while !done() {
        assert!(std::time::Instant::now() < until, "{what}: it did not");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Runs `job` with the active editor.
fn with_active_editor<T: Send + 'static>(
    lapce: &Lapce,
    job: impl FnOnce(&lapce_app::editor::EditorData) -> T + Send + 'static,
) -> T {
    use floem::reactive::SignalGet;
    lapce.with_app(|app| {
        let tab = app.active_window_tab().unwrap();
        job(&tab.main_split.active_editor.get_untracked().unwrap())
    })
}

/// The inline completion that the active editor shows, with its line and column.
fn inline_completion(lapce: &Lapce) -> Option<(String, (usize, usize))> {
    use floem::reactive::SignalGet;
    with_active_editor(lapce, |editor| {
        let doc = editor.doc();
        let text = doc.inline_completion.get_untracked()?;
        Some((text, doc.inline_completion_pos.get_untracked()))
    })
}

#[track_caller]
fn wait_for_inline_completion(lapce: &Lapce, text: &str, at: (usize, usize)) {
    let shown = Some((text.to_string(), at));
    poll(&format!("{text:?} is shown at {at:?}"), || {
        inline_completion(lapce) == shown
    });
}

/// Puts `text` in the place of `range` in the active editor's file, as an edit nobody typed.
fn replace_in_file(
    doc: &lapce_app::doc::Doc,
    range: std::ops::Range<usize>,
    text: &str,
) {
    use lapce_core::{
        cursor::CursorAffinity, editor::EditType, selection::Selection,
    };
    let place = Selection::region(range.start, range.end, CursorAffinity::Backward);
    doc.do_raw_edit(&[(place, text)], EditType::Other).unwrap();
}

fn an_inline_completion_asked_for_an_older_text_is_not_shown() {
    use crate::language_server::Script;
    let script = Script::new()
        .inline_completion_after_a_change("old")
        .inline_completion("new");
    let mut lapce = with_inline_completions(script);
    type_for_inline_completion(&mut lapce, "p");
    with_active_editor(&lapce, |editor| {
        replace_in_file(&editor.doc(), 0..0, "\u{f6}\u{f6}\n")
    });
    // The answer is there once Lapce settles.
    lapce.settle();
    assert_eq!(inline_completion(&lapce), None);
    type_for_inline_completion(&mut lapce, "r");
    wait_for_inline_completion(&lapce, "new", (2, 2));
}

fn an_inline_completion_goes_along_with_the_text_it_is_for() {
    use crate::language_server::Script;
    let mut lapce =
        with_inline_completions(Script::new().inline_completion("rintln"));
    type_for_inline_completion(&mut lapce, "p");
    wait_for_inline_completion(&lapce, "rintln", (1, 1));
    with_active_editor(&lapce, |editor| {
        replace_in_file(&editor.doc(), 0..0, "\u{f6}\u{f6}\n")
    });
    lapce.settle();
    assert_eq!(
        inline_completion(&lapce),
        Some(("rintln".to_string(), (2, 1))),
        "it is still behind the p"
    );
    lapce.press_key("Tab", &[]);
    lapce.settle();
    assert_eq!(
        lapce.document_text("a.txt").as_deref(),
        Some("\u{f6}\u{f6}\nalpha\nprintln")
    );
}

fn an_accepted_inline_completion_takes_the_place_of_what_was_typed_of_it() {
    use crate::language_server::Script;
    let script = Script::new()
        .inline_completion("rintln")
        .inline_completion_after_a_change("late");
    let mut lapce = with_inline_completions(script);
    type_for_inline_completion(&mut lapce, "p");
    wait_for_inline_completion(&lapce, "rintln", (1, 1));
    type_for_inline_completion(&mut lapce, "r");
    wait_for_inline_completion(&lapce, "intln", (1, 2));
    lapce.press_key("Tab", &[]);
    lapce.settle();
    assert_eq!(
        lapce.document_text("a.txt").as_deref(),
        Some("alpha\nprintln")
    );
}

fn an_edit_of_another_file_leaves_an_inline_completion() {
    use floem::reactive::SignalGet;

    use crate::language_server::Script;
    let script = Script::new().inline_completion("rintln");
    let fixture = Fixture::new()
        .file("a.txt", "alpha\n")
        .file("b.txt", "beta\n");
    let mut lapce = Lapce::start(fixture.language_server(script));
    open_confirmed(&mut lapce, "b.txt");
    open_confirmed(&mut lapce, "a.txt");
    lapce.focus_editor();
    type_for_inline_completion(&mut lapce, "p");
    wait_for_inline_completion(&lapce, "rintln", (1, 1));
    with_first_tab(&mut lapce, |tab| {
        let docs = tab.main_split.docs.get_untracked();
        let other = docs.iter().find(|(path, _)| path.ends_with("b.txt"));
        replace_in_file(other.unwrap().1, 0..5, "");
    });
    assert_eq!(
        inline_completion(&lapce),
        Some(("rintln".to_string(), (1, 1)))
    );
    lapce.press_key("Tab", &[]);
    lapce.settle();
    assert_eq!(
        lapce.document_text("a.txt").as_deref(),
        Some("alpha\nprintln")
    );
}

fn an_inline_completion_ends_with_the_text_it_is_for() {
    use crate::language_server::Script;
    let mut lapce =
        with_inline_completions(Script::new().inline_completion("rintln"));
    type_for_inline_completion(&mut lapce, "p");
    wait_for_inline_completion(&lapce, "rintln", (1, 1));
    with_active_editor(&lapce, |editor| {
        let doc = editor.doc();
        doc.reload(floem_rope::Rope::from("\u{f6}"), true);
    });
    lapce.settle();
    assert_eq!(inline_completion(&lapce), None, "its text is gone");
    type_for_inline_completion(&mut lapce, "x");
    lapce.settle();
    let text = lapce.document_text("a.txt").unwrap();
    assert!(text.contains('x') && text.contains('\u{f6}'), "{text:?}");
}

fn an_inline_completion_that_no_longer_fits_is_not_accepted() {
    use crate::language_server::Script;
    let script = Script::new()
        .inline_completion("rintln")
        .inline_completion_after_a_change("late");
    let mut lapce = with_inline_completions(script);
    type_for_inline_completion(&mut lapce, "p");
    wait_for_inline_completion(&lapce, "rintln", (1, 1));
    type_for_inline_completion(&mut lapce, "x");
    assert_eq!(inline_completion(&lapce), None);
    lapce.press_key("Tab", &[]);
    lapce.settle();
    let text = lapce.document_text("a.txt").unwrap();
    assert!(
        !text.contains("rintln") && text.trim_end() == "alpha\npx",
        "Tab puts in what no one sees: {text:?}"
    );
}

fn the_next_inline_completion_is_the_one_shown() {
    use crate::language_server::Script;
    use floem::reactive::SignalUpdate;
    let mut lapce =
        with_inline_completions(Script::new().inline_completion("rintln"));
    type_for_inline_completion(&mut lapce, "p");
    wait_for_inline_completion(&lapce, "rintln", (1, 1));
    with_active_editor(&lapce, |editor| {
        editor.common.inline_completion.update(|completion| {
            let mut second = completion.items[0].clone();
            second.insert_text = "anic".to_string();
            completion.items.push_back(second);
        })
    });
    for shown in ["anic", "rintln"] {
        lapce.press_key("]", &["alt"]);
        wait_for_inline_completion(&lapce, shown, (1, 1));
    }
    lapce.press_key("[", &["alt"]);
    wait_for_inline_completion(&lapce, "anic", (1, 1));
}

/// The places in its items are those of the text before the edit.
fn an_edit_before_the_word_closes_its_completion() {
    use floem::reactive::SignalWith;
    use lapce_app::completion::CompletionStatus;

    use crate::language_server::Script;
    let is_open = |lapce: &Lapce| {
        with_active_editor(lapce, |editor| {
            editor.common.completion.with_untracked(|completion| {
                completion.status != CompletionStatus::Inactive
                    && !completion.filtered_items.is_empty()
            })
        })
    };
    let script = Script::new().completion("zebra", "zebra");
    let fixture = Fixture::new().file("a.txt", "\nalpha\n");
    let mut lapce = Lapce::start(fixture.language_server(script));
    open_confirmed(&mut lapce, "a.txt");
    with_active_editor(&lapce, |editor| {
        use floem::reactive::SignalUpdate;
        use lapce_core::{cursor::CursorAffinity, selection::Selection};
        editor.cursor().update(|cursor| {
            cursor.set_insert(Selection::caret(0, CursorAffinity::Backward))
        });
    });
    lapce.settle();
    type_z_for_completion(&mut lapce);
    lapce.wait_until_app("the completion opens", is_open);
    with_active_editor(&lapce, |editor| {
        let end = editor.doc().buffer.with_untracked(|b| b.to_string()).len();
        replace_in_file(&editor.doc(), end..end, "x")
    });
    lapce.settle();
    assert!(is_open(&lapce), "an edit after the word leaves it");
    with_active_editor(&lapce, |editor| {
        replace_in_file(&editor.doc(), 0..0, "\u{f6}\n")
    });
    lapce.settle();
    assert!(!is_open(&lapce), "an edit before the word closes it");
    lapce.type_keys("e");
    lapce.wait_until_app("the next letter asks anew", is_open);
    lapce.press_key("Enter", &[]);
    lapce.settle();
    assert_eq!(
        lapce.document_text("a.txt").as_deref(),
        Some("\u{f6}\nzebra\nalpha\nx")
    );
}

fn the_completion_lens_loses_a_letter_for_each_one_typed() {
    use floem::reactive::SignalGet;
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "one\ntwo\n"));
    open_confirmed(&mut lapce, "a.txt");
    let lens = with_active_editor(&lapce, |editor| {
        let doc = editor.doc();
        doc.set_completion_lens("\u{f6}\u{df}e".to_string(), 1, 3);
        replace_in_file(&doc, 7..7, "o");
        replace_in_file(&doc, 0..0, "zero\n");
        (doc.completion_lens(), doc.completion_pos.get_untracked())
    });
    assert_eq!(lens, (Some("\u{df}e".to_string()), (2, 4)));
}

/// Gives a JSON file the syntax tree of its text, which no installed grammar makes here.
pub fn set_tree(doc: &lapce_app::doc::Doc) {
    use std::sync::Arc;

    use floem::reactive::SignalWith;
    use lapce_core::{
        language::LapceLanguage,
        syntax::{Syntax, SyntaxLayers, highlight::HighlightConfiguration},
    };
    let config =
        HighlightConfiguration::new(tree_sitter_json::language(), "", "", "")
            .unwrap();
    let text = doc
        .buffer
        .with_untracked(|b| floem_rope::Rope::from(b.to_string()));
    let mut syntax = Syntax::from_language(LapceLanguage::Json);
    syntax.layers = Some(SyntaxLayers::new(Some(&text), Arc::new(config)));
    syntax.rev = doc.rev();
    syntax.text = text;
    doc.set_syntax(syntax);
}

fn a_bracket_is_looked_for_in_the_text_that_is_there() {
    use floem::views::editor::text::Document;
    let mut lapce = Lapce::start(Fixture::new().file("a.json", "[ [1], 2 ]\n"));
    open_confirmed(&mut lapce, "a.json");
    // One job, so that the tree stays that of the text before the edit.
    let found = with_active_editor(&lapce, |editor| {
        let doc = editor.doc();
        set_tree(&doc);
        let look = |open, close| {
            (
                doc.find_matching_pair(open),
                doc.find_matching_pair(close),
                doc.find_unmatched(open + 1, true, '['),
                doc.find_unmatched(open + 1, false, ']'),
            )
        };
        let before = look(2, 4);
        replace_in_file(&doc, 0..0, "\u{f6}\n");
        (before, look(5, 7))
    });
    assert_eq!(found, ((4, 2, 2, 4), (7, 5, 5, 7)));
}

fn a_closing_bracket_is_indented_by_the_text_that_is_there() {
    use floem::reactive::{SignalUpdate, SignalWith};
    use lapce_app::keypress::KeyPressFocus;
    use lapce_core::{cursor::CursorAffinity, selection::Selection};
    let text = "[\n    [\n        1\n        ";
    let mut lapce = Lapce::start(Fixture::new().file("a.json", text));
    open_confirmed(&mut lapce, "a.json");
    let typed = with_active_editor(&lapce, |editor| {
        let doc = editor.doc();
        set_tree(&doc);
        replace_in_file(&doc, 0..0, "[1,\n");
        let text = || doc.buffer.with_untracked(|b| b.to_string());
        let end = Selection::caret(text().len(), CursorAffinity::Backward);
        editor.cursor().update(|cursor| cursor.set_insert(end));
        editor.receive_char("]");
        text()
    });
    assert_eq!(typed, "[1,\n[\n    [\n        1\n    ]");
}

fn the_scripted_server_receives_initialize_initialized_did_open_then_completion() {
    use crate::language_server::Script;
    let mut lapce = Lapce::start(
        Fixture::new()
            .file("a.txt", "alpha\n")
            .language_server(Script::new().completion("zebra", "zebra")),
    );
    open_confirmed(&mut lapce, "a.txt");
    lapce.focus_editor();
    type_z_for_completion(&mut lapce);
    let uri = url::Url::from_file_path(lapce.fixture.workspace().join("a.txt"))
        .unwrap()
        .to_string();
    let received = lapce.fixture.server_received();
    let methods: Vec<&str> = received
        .iter()
        .filter_map(|m| m["method"].as_str())
        .collect();
    let at = |method: &str| {
        methods
            .iter()
            .position(|m| *m == method)
            .unwrap_or_else(|| panic!("no {method} in {methods:?}"))
    };
    assert!(
        at("initialize") < at("initialized")
            && at("initialized") < at("textDocument/didOpen")
            && at("textDocument/didOpen") < at("textDocument/completion"),
        "the order: {methods:?}"
    );
    for method in ["textDocument/didOpen", "textDocument/completion"] {
        let message = &received[at(method)];
        assert_eq!(
            message["params"]["textDocument"]["uri"], uri,
            "{method}'s file: {message}"
        );
    }
}

fn a_server_that_exits_early_leaves_lapce_running_and_is_logged() {
    use crate::language_server::Script;
    let mut lapce = Lapce::start(
        Fixture::new()
            .file("a.txt", "alpha\n")
            .language_server(Script::new().exit_on("initialize")),
    );
    let profile = lapce.fixture.profile().to_path_buf();
    lapce.wait_until("Lapce logs that the server stopped", move || {
        logged(&profile)
            .lines()
            .any(|line| line.contains("lsp server ") && line.contains(" stopped!"))
    });
    open_confirmed(&mut lapce, "a.txt");
    let outline = lapce.snapshot();
    assert!(
        has_node(&outline, "Tab \"a.txt\""),
        "Lapce still opens a file; outline:\n{outline}"
    );
}

/// Where the editor's sticky-header effect is created, as floem names an effect's site: the
/// `Effect::new` before the first call of `get_sticky_header_info` in `editor/view.rs`.
fn sticky_header_effect_site() -> String {
    const SOURCE: &str = include_str!("../../src/editor/view.rs");
    let lines: Vec<&str> = SOURCE.lines().collect();
    let call = lines
        .iter()
        .position(|line| line.contains("get_sticky_header_info("))
        .expect("editor/view.rs calls get_sticky_header_info");
    let (index, line) = lines[..call]
        .iter()
        .enumerate()
        .rev()
        .find(|(_, line)| line.contains("Effect::new("))
        .expect("the call is inside an effect");
    let column = line.find("Effect::new(").unwrap() + 1;
    format!("lapce-app/src/editor/view.rs:{}:{column}", index + 1)
}

/// A plain-text file has no sticky lines, so its sticky header height stays 0. Opening the file
/// and typing in it rerun the sticky-header computation, which must not write that 0 again:
/// each write restyles the header.
fn a_plain_text_file_opened_and_edited_never_writes_the_sticky_header_height() {
    let fixture = Fixture::new().file("a.txt", "alpha\n");
    let reports = fixture.profile().join("effect-writes");
    std::fs::create_dir_all(&reports).unwrap();
    let mut lapce = Lapce::start(
        fixture.env("FLOEM_EFFECT_WRITES_DIR", reports.to_str().unwrap()),
    );
    open_confirmed(&mut lapce, "a.txt");
    lapce.focus_editor();
    lapce.type_text("x");
    lapce.settle();
    let writes = lapce.effect_writes();
    assert!(!writes.is_empty(), "floem counts effect writes in this run");
    let site = sticky_header_effect_site();
    let sticky: Vec<_> = writes
        .iter()
        .filter(|(_, effect, _)| *effect == site)
        .collect();
    assert!(
        sticky.is_empty(),
        "the sticky-header effect at {site} wrote: {sticky:?}"
    );
}

/// Reads the work counts and checks them against `measured`, the counts this action took when
/// its ceilings were set, plus a margin of 10%, at least 2. An action that needs more work moves
/// its measured counts on purpose.
#[track_caller]
#[cfg(target_os = "linux")]
fn within_budget(lapce: &mut Lapce, action: &str, measured: [(&str, u64); 3]) {
    let counts = lapce.counts();
    for (field, measured) in measured {
        let ceiling = measured + measured.div_ceil(10).max(2);
        let count = counts[field].as_u64().unwrap();
        assert!(
            count <= ceiling,
            "{action}: {field} {count} is over its ceiling {ceiling}, set from {measured}; \
             all counts: {counts}"
        );
    }
}

/// Settles, then reads the counts so the next read holds only the action's work, and checks
/// that nothing ran in between.
#[track_caller]
#[cfg(target_os = "linux")]
fn start_counting(lapce: &mut Lapce) {
    lapce.settle();
    lapce.counts();
    lapce.settle();
    let idle = lapce.counts();
    for field in ["effect_runs", "restyles", "layouts"] {
        assert_eq!(idle[field], 0, "{field} with nothing to do: {idle}");
    }
}

#[cfg(target_os = "linux")]
fn resizing_the_window_stays_within_its_work_budget() {
    let mut lapce = Lapce::start(Fixture::new());
    resized_window_layout(&mut lapce, 1200, 900);
    start_counting(&mut lapce);
    resized_window_layout(&mut lapce, 1100, 800);
    within_budget(
        &mut lapce,
        "resizing the window",
        [("effect_runs", 8), ("restyles", 20), ("layouts", 2)],
    );
}

#[cfg(target_os = "linux")]
fn typing_a_character_in_a_10000_line_file_stays_within_its_work_budget() {
    let text: String = (0..10_000).map(|i| format!("line {i}\n")).collect();
    let mut lapce = Lapce::start(Fixture::new().file("big.txt", &text));
    open_confirmed(&mut lapce, "big.txt");
    lapce.focus_editor();
    start_counting(&mut lapce);
    lapce.type_text("x");
    lapce.settle();
    within_budget(
        &mut lapce,
        "typing a character in a 10,000-line file",
        [("effect_runs", 40), ("restyles", 8), ("layouts", 2)],
    );
}

#[cfg(target_os = "linux")]
fn opening_a_file_from_the_explorer_stays_within_its_work_budget() {
    let mut lapce = Lapce::start(
        Fixture::new()
            .file("a.txt", "alpha\n")
            .file("b.txt", "beta\n"),
    );
    start_counting(&mut lapce);
    lapce.click_node("Label value=\"a.txt\"");
    lapce.settle();
    within_budget(
        &mut lapce,
        "opening a file from the explorer",
        [("effect_runs", 376), ("restyles", 190), ("layouts", 6)],
    );
}

#[cfg(target_os = "linux")]
fn an_update_of_100_diagnostics_stays_within_its_work_budget() {
    diagnostics_budget(
        |_| {},
        "an update of 100 diagnostics",
        [("effect_runs", 8), ("restyles", 1), ("layouts", 1)],
    );
}

#[cfg(target_os = "linux")]
fn an_update_of_100_diagnostics_after_switching_away_from_the_problem_panel_stays_within_its_work_budget()
 {
    diagnostics_budget(
        |lapce| {
            lapce.click_panel_switcher("Problems");
            lapce.settle();
            lapce.click_panel_switcher("Terminal");
        },
        "an update of 100 diagnostics after switching away from the problem panel",
        [("effect_runs", 8), ("restyles", 1), ("layouts", 1)],
    );
}

#[cfg(target_os = "linux")]
fn an_update_of_100_diagnostics_after_closing_the_problem_panel_stays_within_its_work_budget()
 {
    diagnostics_budget(
        |lapce| {
            lapce.click_panel_switcher("Problems");
            lapce.settle();
            lapce.click_node("Button \"Toggle Bottom Panel\"");
        },
        "an update of 100 diagnostics after closing the problem panel",
        [("effect_runs", 8), ("restyles", 1), ("layouts", 1)],
    );
}

#[cfg(target_os = "linux")]
fn an_update_of_100_diagnostics_with_the_problem_panel_shown_stays_within_its_work_budget()
 {
    diagnostics_budget(
        |lapce| lapce.click_panel_switcher("Problems"),
        "an update of 100 diagnostics with the problem panel shown",
        [("effect_runs", 1814), ("restyles", 2423), ("layouts", 2)],
    );
}

/// The work of one update of 100 diagnostics for an open file, after `before` sets up the panels.
#[cfg(target_os = "linux")]
fn diagnostics_budget(
    before: impl FnOnce(&mut Lapce),
    what: &str,
    ceilings: [(&str, u64); 3],
) {
    use crate::language_server::{Script, diagnostic};
    let text: String = (0..100).map(|i| format!("line {i}\n")).collect();
    let diagnostics = (0..100)
        .map(|line| diagnostic(line, 4, 1, "an error"))
        .collect();
    let mut lapce = Lapce::start(
        Fixture::new()
            .file("a.txt", &text)
            .language_server(Script::new().on_signal(diagnostics)),
    );
    open_confirmed(&mut lapce, "a.txt");
    let fixture = lapce.fixture.clone();
    lapce.wait_until("the server has the file open", move || {
        fixture
            .server_received()
            .iter()
            .any(|m| m["method"] == "textDocument/didOpen")
    });
    before(&mut lapce);
    start_counting(&mut lapce);
    lapce.fixture.signal_server();
    lapce.wait_for("100 errors", |o| status_counts(o).0 == Some("100"));
    lapce.settle();
    within_budget(&mut lapce, what, ceilings);
}

/// The problem panel's rows as (section, file, message, severity), sorted: each section is a
/// ListBox, each file in it a Group, and each diagnostic in that a ListBoxOption named by its
/// message, with its severity as its description.
fn problem_rows(outline: &str) -> Vec<(String, String, String, String)> {
    let indent = |line: &str| line.len() - line.trim_start().len();
    let name = |line: &str| line.split('"').nth(1).unwrap_or_default().to_string();
    let lines: Vec<&str> = outline.lines().collect();
    let enclosing = |i: usize, role: &str| {
        let prefix = format!("{role} \"");
        let mut depth = indent(lines[i]);
        lines[..i].iter().rev().find_map(|above| {
            if indent(above) >= depth {
                return None;
            }
            depth = indent(above);
            above.trim_start().starts_with(&prefix).then(|| name(above))
        })
    };
    let mut rows = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        if !line.trim_start().starts_with("ListBoxOption \"") {
            continue;
        }
        let (Some(file), Some(section)) =
            (enclosing(i, "Group"), enclosing(i, "ListBox"))
        else {
            continue;
        };
        rows.push((
            section,
            file,
            name(line),
            description_of(line).unwrap_or_default().to_string(),
        ));
    }
    rows.sort();
    rows
}

fn row(
    section: &str,
    file: &str,
    message: &str,
    severity: &str,
) -> (String, String, String, String) {
    (section.into(), file.into(), message.into(), severity.into())
}

/// The first row of a problem section whose top is in view.
fn first_row_in_view(outline: &str, section: &str) -> Option<String> {
    let (_, top, _, _) =
        find_node(outline, &format!("ListBox \"{section}\"")).and_then(bounds)?;
    let rows = subtree(outline, &format!("ListBox \"{section}\""))?;
    rows.into_iter()
        .filter(|node| node.starts_with("ListBoxOption \""))
        .find(|node| bounds(node).is_some_and(|(_, y, _, _)| y >= top))
        .map(|node| node.split('"').nth(1).unwrap_or_default().to_string())
}

/// Lapce with the scripted server running for a.txt and b.txt, and `script`'s publishes to come.
fn two_files_with_a_server(script: crate::language_server::Script) -> Lapce {
    with_a_server(
        Fixture::new()
            .file("a.txt", "alpha\nbeta\n")
            .file("b.txt", "gamma\ndelta\nepsilon\n"),
        script,
    )
}

/// Lapce on `fixture` with the scripted server running, and `script`'s publishes to come.
fn with_a_server(fixture: Fixture, script: crate::language_server::Script) -> Lapce {
    let mut lapce = Lapce::start(fixture.language_server(script));
    lapce.settle();
    let fixture = lapce.fixture.clone();
    lapce.wait_until("the server is initialized", move || {
        fixture
            .server_received()
            .iter()
            .any(|m| m["method"] == "initialized")
    });
    lapce
}

fn the_problem_panel_lists_diagnostics_by_message_and_severity_while_shown() {
    use crate::language_server::{Script, diagnostic};
    let mut lapce = two_files_with_a_server(
        Script::new()
            .on_signal_for(
                "a.txt",
                vec![
                    diagnostic(0, 5, 1, "error in a"),
                    diagnostic(1, 4, 2, "warning in a"),
                ],
            )
            .on_signal_for("b.txt", vec![diagnostic(0, 5, 1, "error in b")])
            .on_signal_for("a.txt", vec![]),
    );
    lapce.fixture.signal_server();
    lapce.wait_for("a's error and warning", |o| {
        status_counts(o) == (Some("1"), Some("1"))
    });
    lapce.click_panel_switcher("Problems");
    let listed = vec![
        row("Errors", "a.txt", "error in a", "error"),
        row("Warnings", "a.txt", "warning in a", "warning"),
    ];
    lapce.wait_for("published while hidden, listed when shown", |o| {
        problem_rows(o) == listed
    });
    lapce.fixture.signal_server();
    let listed = vec![
        row("Errors", "a.txt", "error in a", "error"),
        row("Errors", "b.txt", "error in b", "error"),
        row("Warnings", "a.txt", "warning in a", "warning"),
    ];
    lapce.wait_for("b's error listed while shown", |o| {
        problem_rows(o) == listed
    });
    lapce.wait_for("b's error counted", |o| {
        status_counts(o) == (Some("2"), Some("1"))
    });
    lapce.fixture.signal_server();
    let listed = vec![row("Errors", "b.txt", "error in b", "error")];
    lapce.wait_for("a's rows gone when a is cleared", |o| {
        problem_rows(o) == listed
    });
    lapce.wait_for("a's diagnostics uncounted", |o| {
        status_counts(o) == (Some("1"), Some("0"))
    });
}

fn clicking_a_listed_diagnostic_opens_its_file_at_its_location() {
    use crate::language_server::{Script, diagnostic};
    let mut lapce = two_files_with_a_server(
        Script::new()
            .on_signal_for("b.txt", vec![diagnostic(2, 7, 1, "error in b")]),
    );
    lapce.fixture.signal_server();
    lapce.wait_for("b's error", |o| status_counts(o).0 == Some("1"));
    lapce.click_panel_switcher("Problems");
    lapce.settle();
    lapce.click_node("ListBoxOption \"error in b\"");
    lapce.wait_for("b.txt open at line 3", |o| {
        find_node(o, "Tab \"b.txt\"").is_some_and(|tab| has_state(tab, "selected"))
            && has_node(o, "Label value=\"Ln 3, Col 1")
    });
}

fn showing_and_hiding_the_problem_panel_repeatedly_raises_nothing() {
    use crate::language_server::{Script, diagnostic};
    let mut lapce = two_files_with_a_server(
        Script::new()
            .on_signal_for("a.txt", vec![diagnostic(0, 5, 1, "error in a")]),
    );
    lapce.fixture.signal_server();
    lapce.wait_for("a's error", |o| status_counts(o).0 == Some("1"));
    for _ in 0..3 {
        lapce.click_panel_switcher("Problems");
        lapce.settle();
        lapce.click_panel_switcher("Terminal");
        lapce.settle();
        lapce.click_panel_switcher("Problems");
        lapce.settle();
        lapce.click_node("Button \"Toggle Bottom Panel\"");
        lapce.settle();
        lapce.click_node("Button \"Toggle Bottom Panel\"");
        lapce.settle();
    }
    let outline = lapce.snapshot();
    assert_eq!(
        problem_rows(&outline),
        vec![row("Errors", "a.txt", "error in a", "error")],
        "shown again after the toggles; outline:\n{outline}"
    );
}

fn a_collapsed_file_stays_collapsed_when_the_problem_panel_is_hidden_and_shown() {
    use crate::language_server::{Script, diagnostic};
    let mut lapce = two_files_with_a_server(Script::new().on_signal_for(
        "a.txt",
        vec![
            diagnostic(0, 5, 1, "first error in a"),
            diagnostic(1, 4, 1, "second error in a"),
        ],
    ));
    lapce.fixture.signal_server();
    lapce.wait_for("a's errors", |o| status_counts(o).0 == Some("2"));
    lapce.click_panel_switcher("Problems");
    lapce.settle();
    let (x, y, w, _) = lapce.node_bounds("Group \"a.txt\"");
    lapce.click_at(x + w / 2.0, y + 4.0);
    lapce.wait_for("a.txt listed and collapsed", |o| {
        has_node(o, "Group \"a.txt\"") && problem_rows(o).is_empty()
    });
    lapce.click_panel_switcher("Terminal");
    lapce.settle();
    lapce.click_panel_switcher("Problems");
    lapce.settle();
    let outline = lapce.snapshot();
    assert!(
        has_node(&outline, "Group \"a.txt\"") && problem_rows(&outline).is_empty(),
        "a.txt is listed and still collapsed after switching panels; outline:\n{outline}"
    );
    toggle_the_bottom_panel_twice(&mut lapce);
    let outline = lapce.snapshot();
    assert!(
        has_node(&outline, "Group \"a.txt\"") && problem_rows(&outline).is_empty(),
        "a.txt is listed and still collapsed after toggling the bottom panel; outline:\n{outline}"
    );
}

fn toggle_the_bottom_panel_twice(lapce: &mut Lapce) {
    lapce.click_node("Button \"Toggle Bottom Panel\"");
    lapce.settle();
    lapce.click_node("Button \"Toggle Bottom Panel\"");
    lapce.settle();
}

fn a_scrolled_problem_section_keeps_its_offset_when_the_panel_is_hidden_and_shown() {
    use crate::language_server::{Script, diagnostic};
    let text: String = (0..60).map(|i| format!("line {i}\n")).collect();
    let diagnostics = (0..60)
        .map(|line| diagnostic(line, 4, 1, &format!("error {line:02}")))
        .collect();
    let mut lapce = with_a_server(
        Fixture::new().file("a.txt", &text),
        Script::new().on_signal_for("a.txt", diagnostics),
    );
    lapce.fixture.signal_server();
    lapce.wait_for("60 errors", |o| status_counts(o).0 == Some("60"));
    lapce.click_panel_switcher("Problems");
    lapce.settle();
    lapce.scroll_into_view("ListBoxOption \"error 59\"");
    lapce.settle();
    let outline = lapce.snapshot();
    let scrolled = first_row_in_view(&outline, "Errors");
    assert!(
        scrolled.as_deref().is_some_and(|first| first != "error 00"),
        "scrolled down, the first row in view is {scrolled:?}; outline:\n{outline}"
    );
    lapce.click_panel_switcher("Terminal");
    lapce.settle();
    lapce.click_panel_switcher("Problems");
    lapce.settle();
    let outline = lapce.snapshot();
    assert_eq!(
        first_row_in_view(&outline, "Errors"),
        scrolled,
        "after switching panels; outline:\n{outline}"
    );
    toggle_the_bottom_panel_twice(&mut lapce);
    let outline = lapce.snapshot();
    assert_eq!(
        first_row_in_view(&outline, "Errors"),
        scrolled,
        "after toggling the bottom panel; outline:\n{outline}"
    );
}

/// The window's size in layout units, the resize drag areas in window coordinates with their
/// directions, and the panel available size less the room the title and status bars take.
pub struct WindowLayout {
    window: floem::kurbo::Size,
    drag_areas_hidden: bool,
    drag_areas: Vec<floem::kurbo::Rect>,
    panel_space: floem::kurbo::Size,
}

/// Resizes Lapce's window to `width` by `height` physical pixels and reads its layout.
pub fn resized_window_layout(
    lapce: &mut Lapce,
    width: u32,
    height: u32,
) -> WindowLayout {
    lapce.with_headless(move |lapce| {
        let window = lapce.app.windows()[0];
        lapce.app.send_window_event(
            window,
            winit::event::WindowEvent::SurfaceResized(
                winit::dpi::PhysicalSize::new(width, height),
            ),
        );
    });
    lapce.settle();
    window_layout(lapce)
}

fn window_layout(lapce: &mut Lapce) -> WindowLayout {
    lapce.with_app(|app| {
        use floem::reactive::SignalGet;
        let windows = app.windows.get_untracked();
        let window = windows.values().next().unwrap();
        let root = window.common.app_view_id.get_untracked();
        let in_window = |id: floem::ViewId| {
            let mut rect = id.layout_rect_in_parent();
            let mut parent = id.parent();
            while let Some(above) = parent.filter(|above| *above != root) {
                rect = rect + above.layout_rect_in_parent().origin().to_vec2();
                parent = above.parent();
            }
            rect
        };
        let mut pending = vec![root];
        let mut areas = None;
        while let Some(id) = pending.pop() {
            if id.debug_name().contains("Drag Resize Areas") {
                areas = Some(id);
                break;
            }
            pending.extend(id.children());
        }
        let areas = areas.expect("the drag resize areas");
        let tabs = window.window_tabs.get_untracked();
        let tab = &tabs[window.active.get_untracked()].1;
        let available = tab.panel.available_size.get_untracked();
        WindowLayout {
            window: root.layout_rect_in_parent().size(),
            drag_areas_hidden: areas.is_hidden(),
            drag_areas: areas.children().into_iter().map(in_window).collect(),
            panel_space: floem::kurbo::Size::new(
                available.width,
                available.height
                    + tab.title_height.get_untracked()
                    + tab.status_height.get_untracked(),
            ),
        }
    })
}

/// Lapce shows the drag areas only off macOS with the custom titlebar on.
const DRAG_AREAS_SHOW: bool = !cfg!(target_os = "macos");

/// The panel space with the bars is the window. Where the drag areas show, they run west,
/// north, east, south, then two each for the north-west, north-east, south-west and south-east
/// corners, and each starts on the window and touches the edges its direction names.
#[track_caller]
fn assert_fits(layout: &WindowLayout, drag_areas_show: bool) {
    let close = |a: f64, b: f64| (a - b).abs() < 0.01;
    let (width, height) = (layout.window.width, layout.window.height);
    assert!(
        close(layout.panel_space.width, width)
            && close(layout.panel_space.height, height),
        "the panel space with the bars, {:?}, is the window, {:?}",
        layout.panel_space,
        layout.window
    );
    assert_eq!(
        layout.drag_areas_hidden, !drag_areas_show,
        "the drag areas are hidden"
    );
    if !drag_areas_show {
        return;
    }
    let names = [
        "west",
        "north",
        "east",
        "south",
        "north-west",
        "north-west",
        "north-east",
        "north-east",
        "south-west",
        "south-west",
        "south-east",
        "south-east",
    ];
    assert_eq!(
        layout.drag_areas.len(),
        names.len(),
        "{:?}",
        layout.drag_areas
    );
    for (name, rect) in names.iter().zip(&layout.drag_areas) {
        let at =
            format!("the {name} drag area {rect:?} in a {width}x{height} window");
        assert!(
            rect.x0 >= 0.0 && rect.y0 >= 0.0,
            "{at} starts on the window"
        );
        assert!(
            rect.x1 <= width + 0.01 && rect.y1 <= height + 0.01,
            "{at} ends on the window"
        );
        if name.contains("west") {
            assert!(close(rect.x0, 0.0), "{at} touches the west edge");
        }
        if name.contains("north") {
            assert!(close(rect.y0, 0.0), "{at} touches the north edge");
        }
        if name.contains("east") {
            assert!(close(rect.x1, width), "{at} touches the east edge");
        }
        if name.contains("south") {
            assert!(close(rect.y1, height), "{at} touches the south edge");
        }
    }
}

fn at_ui_scale_1_2_the_window_edges_and_panel_space_fit_the_window() {
    let mut lapce = Lapce::start(Fixture::new().settings("[ui]\nscale = 1.2"));
    let layout = resized_window_layout(&mut lapce, 1200, 900);
    assert!(
        (layout.window.width - 1000.0).abs() < 0.01
            && (layout.window.height - 750.0).abs() < 0.01,
        "1200x900 pixels at scale 1.2: {:?}",
        layout.window
    );
    assert_fits(&layout, DRAG_AREAS_SHOW);
}

fn at_ui_scale_1_the_window_edges_and_panel_space_fit_the_window() {
    let mut lapce = Lapce::start(Fixture::new());
    let layout = resized_window_layout(&mut lapce, 1200, 900);
    assert_eq!(layout.window, floem::kurbo::Size::new(1200.0, 900.0));
    assert_fits(&layout, DRAG_AREAS_SHOW);
}

fn with_the_custom_titlebar_off_the_drag_areas_stay_hidden_and_the_panel_space_fits_the_window()
 {
    let mut lapce = Lapce::start(
        Fixture::new()
            .settings("[core]\ncustom-titlebar = false\n\n[ui]\nscale = 1.2"),
    );
    let layout = resized_window_layout(&mut lapce, 1200, 900);
    assert_fits(&layout, false);
}

fn a_ui_scale_change_with_no_resize_moves_the_panel_space_to_the_window() {
    let mut lapce = Lapce::start(Fixture::new().settings("[ui]\nscale = 1.2"));
    let before = resized_window_layout(&mut lapce, 1200, 900);
    lapce.run_command("Zoom In");
    lapce.settle();
    let after = window_layout(&mut lapce);
    assert!(
        after.window.width < before.window.width - 1.0,
        "zooming in shrinks the window in layout units: {:?} then {:?}",
        before.window,
        after.window
    );
    assert_fits(&after, DRAG_AREAS_SHOW);
}

/// The editor groups by where they are on screen: left to right, then top to bottom.
fn groups_on_screen(
    lapce: &Lapce,
) -> Vec<(lapce_app::id::EditorTabId, (f64, f64, f64, f64))> {
    lapce.with_app(|app| {
        use floem::reactive::{SignalGet, SignalWith};
        let mut groups: Vec<_> = app
            .active_window_tab()
            .unwrap()
            .main_split
            .editor_tabs
            .get_untracked()
            .iter()
            .map(|(id, tab)| {
                let rect = tab.with_untracked(|tab| {
                    tab.layout_rect.with_origin(tab.window_origin)
                });
                (*id, (rect.x0, rect.y0, rect.width(), rect.height()))
            })
            .collect();
        groups
            .sort_by(|(_, a), (_, b)| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
        groups
    })
}

fn active_group(lapce: &Lapce) -> Option<lapce_app::id::EditorTabId> {
    lapce.with_app(|app| {
        use floem::reactive::SignalGet;
        app.active_window_tab()
            .unwrap()
            .main_split
            .active_editor_tab
            .get_untracked()
    })
}

/// Makes the group `n`-th from the left active by clicking inside it.
fn click_group(lapce: &mut Lapce, n: usize) {
    let (_, (x, y, w, h)) = groups_on_screen(lapce)[n];
    lapce.click_at(x + w / 2.0, y + h / 2.0);
    lapce.settle();
}

/// Open Editors lists "Group 1" to "Group n" top to bottom, and a click on a file row under
/// "Group n" makes the group n-th from the left active.
fn assert_open_editors_match_the_screen(lapce: &mut Lapce) {
    let on_screen = groups_on_screen(lapce);
    let outline = lapce.snapshot();
    let labels: Vec<&str> = nodes(&outline)
        .filter(|node| node.starts_with("Label value=\"Group "))
        .collect();
    let expected: Vec<String> = (1..=on_screen.len())
        .map(|n| format!("Label value=\"Group {n}\""))
        .collect();
    assert!(
        labels.len() == expected.len()
            && labels
                .iter()
                .zip(&expected)
                .all(|(label, e)| label.starts_with(e.as_str())),
        "the groups are listed as {expected:?}; listed: {labels:?}"
    );
    for (n, (expected, _)) in on_screen.iter().enumerate() {
        let group = format!("Label value=\"Group {}\"", n + 1);
        let outline = lapce.snapshot();
        let row = nodes(&outline)
            .skip_while(|node| !node.starts_with(&group))
            .skip(1)
            .find(|node| node.starts_with("Label value=\""))
            .unwrap_or_else(|| {
                panic!("a file row under {group}; outline:\n{outline}")
            });
        let id = node_id(row).unwrap();
        lapce.scroll_node_into_view(id);
        lapce.settle();
        let outline = lapce.snapshot();
        let (x, y, w, h) = nodes(&outline)
            .find(|node| node_id(node) == Some(id))
            .and_then(bounds)
            .unwrap_or_else(|| {
                panic!("the row under {group} has bounds; outline:\n{outline}")
            });
        lapce.click_at(x + w / 2.0, y + h / 2.0);
        lapce.settle();
        assert_eq!(
            active_group(lapce),
            Some(*expected),
            "clicking {row} under {group} makes the group {} from the left active; \
             groups on screen: {on_screen:?}",
            n + 1
        );
    }
}

/// a.txt split twice from the first group, so the groups are A | C | B by creation.
fn three_groups(fixture: Fixture) -> Lapce {
    let mut lapce = Lapce::start(fixture.file("a.txt", "alpha\n"));
    open_confirmed(&mut lapce, "a.txt");
    lapce.run_command("Split Vertical");
    lapce.settle();
    click_group(&mut lapce, 0);
    lapce.run_command("Split Vertical");
    lapce.settle();
    assert_eq!(groups_on_screen(&lapce).len(), 3, "three groups");
    lapce
}

fn each_open_editors_group_is_its_split_from_the_left() {
    let mut lapce = three_groups(Fixture::new());
    assert_open_editors_match_the_screen(&mut lapce);
}

fn open_editors_follows_a_split_exchange() {
    let mut lapce = three_groups(Fixture::new());
    assert_open_editors_match_the_screen(&mut lapce);
    let before = groups_on_screen(&lapce);
    click_group(&mut lapce, 0);
    lapce.run_command("Split Exchange");
    lapce.settle();
    let after = groups_on_screen(&lapce);
    assert_eq!(
        (after[0].0, after[1].0),
        (before[1].0, before[0].0),
        "Split Exchange swaps the first two groups"
    );
    assert_open_editors_match_the_screen(&mut lapce);
}

/// Clicks `name` in the file explorer by the row's label: a row is as wide as the workspace's
/// path, so its middle can be outside the panel.
#[track_caller]
fn click_explorer_row(lapce: &mut Lapce, name: &str) {
    let outline = lapce.snapshot();
    let label = format!("Label value=\"{name}\"");
    let (x, y, w, h) = subtree(&outline, &format!("TreeItem \"{name}\""))
        .and_then(|row| row.into_iter().find(|node| node.starts_with(&label)))
        .and_then(bounds)
        .unwrap_or_else(|| {
            panic!("no {name} row with a label; outline:\n{outline}")
        });
    lapce.click_at(x + w / 2.0, y + h / 2.0);
}

fn a_file_open_in_two_other_groups_opens_in_the_leftmost() {
    let mut lapce = Lapce::start(
        Fixture::new()
            .file("a.txt", "alpha\n")
            .file("b.txt", "beta\n"),
    );
    open_confirmed(&mut lapce, "a.txt");
    lapce.run_command("Split Vertical");
    lapce.settle();
    click_group(&mut lapce, 1);
    click_explorer_row(&mut lapce, "b.txt");
    lapce.settle();
    lapce.go_to_location();
    lapce.run_command("Split Vertical");
    lapce.settle();
    let on_screen = groups_on_screen(&lapce);
    assert_eq!(on_screen.len(), 3, "three groups");
    click_group(&mut lapce, 0);
    click_explorer_row(&mut lapce, "b.txt");
    lapce.settle();
    assert_eq!(
        active_group(&lapce),
        Some(on_screen[1].0),
        "b.txt, open in the second and third groups from the left, opens in the second; \
         groups on screen: {on_screen:?}"
    );
}

/// The groups are saved with none focused and restored by Reload Window, which leaves tabs and
/// no active one.
fn with_no_active_group_a_file_opens_in_the_leftmost() {
    let mut lapce = three_groups(Fixture::new().file("b.txt", "beta\n"));
    lapce.with_app(|app| {
        use floem::reactive::SignalUpdate;
        app.active_window_tab()
            .unwrap()
            .main_split
            .active_editor_tab
            .set(None);
    });
    lapce.run_command("Reload Window");
    lapce.settle();
    assert_eq!(
        groups_on_screen(&lapce).len(),
        3,
        "the three groups are restored"
    );
    assert_eq!(active_group(&lapce), None, "restored with no active group");
    let on_screen = groups_on_screen(&lapce);
    click_explorer_row(&mut lapce, "b.txt");
    lapce.settle();
    assert_eq!(
        active_group(&lapce),
        Some(on_screen[0].0),
        "with no active group, b.txt opens in the leftmost; groups on screen: {on_screen:?}"
    );
}

/// A window narrow enough that the settings list is under its 400 px cap.
const NARROW: (u32, u32) = (690, 600);

/// Opens Settings and returns its list's viewport and the nodes in the list.
fn settings_list(lapce: &mut Lapce) -> ((f64, f64, f64, f64), Vec<String>) {
    lapce.run_command("Open Settings");
    lapce.settle();
    let outline = lapce.snapshot();
    let settings =
        subtree(&outline, "Group \"Settings\"").expect("the Settings page");
    let list = settings
        .iter()
        .filter(|node| node.starts_with("ScrollView"))
        .nth(1)
        .expect("the settings list");
    let viewport = bounds(list).unwrap();
    let id = node_id(list).unwrap();
    let nodes = subtree(&outline, &format!("ScrollView #{id}"))
        .unwrap()
        .into_iter()
        .map(str::to_string)
        .collect();
    (viewport, nodes)
}

/// The "Core: Color Theme" dropdown's box: from its value's left border to its arrow's right
/// padding and border.
fn color_theme_dropdown(outline: &str) -> (f64, f64) {
    let value = find_node(outline, "Label value=\"Lapce Dark\"").and_then(bounds);
    let arrow = nodes(outline)
        .skip_while(|node| !node.starts_with("Label value=\"Lapce Dark\""))
        .nth(1)
        .and_then(bounds);
    let ((x, ..), (ax, _, aw, _)) =
        value.zip(arrow).expect("the color theme dropdown");
    (x - 1.0, ax + aw + 5.0)
}

/// Opens the "Core: Color Theme" dropdown and returns its list's left and right edges.
fn open_color_theme_list(lapce: &mut Lapce) -> (f64, f64) {
    // The whole box: Tab to one that is cut off scrolls the page, which closes the list.
    lapce.scroll_into_view("ComboBox \"Core: Color Theme\"");
    lapce.settle();
    lapce.click_node("Label value=\"Lapce Dark\"");
    lapce.settle();
    let outline = lapce.snapshot();
    let (x, _, w, _) = find_node(&outline, "ListBox \"Core: Color Theme\"")
        .and_then(bounds)
        .unwrap_or_else(|| panic!("the open list; outline:\n{outline}"));
    (x, x + w)
}

fn settings_controls_fit_a_narrow_settings_list() {
    let mut lapce = Lapce::start(Fixture::new());
    resized_window_layout(&mut lapce, NARROW.0, NARROW.1);
    let ((x, _, w, _), nodes) = settings_list(&mut lapce);
    assert!(w < 400.0, "the list is under its 400 px cap: {w}");
    let (left, right) = (x + 50.0, x + w - 50.0);
    let outside: Vec<&String> = nodes
        .iter()
        .filter(|node| {
            bounds(node).is_some_and(|(nx, _, nw, _)| {
                nx < left - 0.5 || nx + nw > right + 0.5
            })
        })
        .collect();
    assert!(
        outside.is_empty(),
        "every view in the list lies within its column, {left} to {right}; outside: {outside:#?}"
    );
}

pub fn move_pointer(lapce: &Lapce, x: f64, y: f64) {
    lapce.with_headless(move |lapce| {
        let window = lapce.app.windows()[0];
        lapce.app.send_window_event(
            window,
            winit::event::WindowEvent::PointerMoved {
                device_id: None,
                position: winit::dpi::PhysicalPosition::new(x, y),
                primary: true,
                source: winit::event::PointerSource::Mouse,
            },
        );
    });
}

/// Turns the wheel by these lines with the pointer at `x`, `y`.
pub fn turn_wheel(lapce: &Lapce, x: f64, y: f64, across: f32, down: f32) {
    move_pointer(lapce, x, y);
    lapce.with_headless(move |lapce| {
        let window = lapce.app.windows()[0];
        lapce.app.send_window_event(
            window,
            winit::event::WindowEvent::MouseWheel {
                device_id: None,
                delta: winit::event::MouseScrollDelta::LineDelta(across, down),
                phase: winit::event::TouchPhase::Moved,
                source: winit::event::ScrollSource::Unknown,
            },
        );
        // The content glides there.
        lapce.app.advance_clock(Duration::from_secs(1));
    });
}

/// How far the editor, or the right one of a diff, scrolls for two turns of the wheel at `x`,
/// `y`, down and then half way back.
fn wheel_scrolls(lapce: &mut Lapce, x: f64, y: f64) -> [f64; 2] {
    wheel_scrolls_by(lapce, x, y, [-2.0, 1.0])
}

fn wheel_scrolls_by(lapce: &mut Lapce, x: f64, y: f64, turns: [f32; 2]) -> [f64; 2] {
    use floem::reactive::SignalGet;
    fn top(lapce: &Lapce) -> f64 {
        read_first_tab(lapce, |tab| {
            let diffs = tab.main_split.diff_editors.get_untracked();
            let editor = match diffs.values().next() {
                Some(diff) => diff.right.clone(),
                None => tab.main_split.active_editor.get_untracked().unwrap(),
            };
            editor.viewport().get_untracked().y0
        })
    }
    turns.map(|lines| {
        let before = top(lapce);
        turn_wheel(lapce, x, y, 0.0, lines);
        lapce.settle();
        top(lapce) - before
    })
}

fn the_wheel_scrolls_as_far_over_the_gutter_as_over_the_text() {
    let text: String = (0..300).map(|line| format!("line {line}\n")).collect();
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", &text));
    open_confirmed(&mut lapce, "a.txt");
    lapce.settle();
    let outline = lapce.snapshot();
    let editor = nodes(&outline).find(|n| n.starts_with("MultilineTextInput"));
    let (left, top, _, _) = editor.and_then(bounds).unwrap();
    let over_text = wheel_scrolls(&mut lapce, left + 100.0, top + 80.0);
    assert_eq!(over_text, [80.0, -40.0], "two lines down and one up");
    // The line numbers, and the breakpoints left of them.
    for x in [left - 25.0, left - 50.0] {
        assert_eq!(
            wheel_scrolls(&mut lapce, x, top + 80.0),
            over_text,
            "at {x}, the text starts at {left}"
        );
    }
}

/// A diff of a file of 300 lines with nine of them changed, and the place of the first button that
/// shows more of the lines folded between them.
pub fn a_folded_diff() -> (Lapce, floem::kurbo::Rect) {
    let lines = |changed: &[usize]| -> String {
        (0..300)
            .map(|line| match changed.contains(&line) {
                true => format!("changed {line}\n"),
                false => format!("line {line}\n"),
            })
            .collect()
    };
    let changed = lines(&[25, 45, 70, 90, 120, 150, 180, 210, 240]);
    let fixture = Fixture::new().file("changed.txt", &lines(&[]));
    let mut lapce =
        Lapce::start(fixture.git("main", &[("changed.txt", changed.as_str())]));
    resized_window_layout(&mut lapce, 1200, 900);
    open_a_diff_editor(&mut lapce);
    let expand = "Label value=\"Expand Down\"";
    let outline =
        lapce.wait_for("the diff folds its lines", |o| has_node(o, expand));
    let (x, y, w, h) = find_node(&outline, expand).and_then(bounds).unwrap();
    (lapce, floem::kurbo::Rect::new(x, y, x + w, y + h))
}

fn the_wheel_over_the_folded_lines_of_a_diff_scrolls_as_over_the_text() {
    let (mut lapce, expand) = a_folded_diff();
    let (x, y) = expand.center().into();
    let on_fold = wheel_scrolls(&mut lapce, x, y);
    let over_text = wheel_scrolls(&mut lapce, x, expand.y0 + 3.0 * expand.height());
    assert_eq!(over_text, [80.0, -40.0], "two lines down and one up");
    assert_eq!(on_fold, over_text);
}

fn a_diff_scrolls_as_far_as_the_lines_it_shows() {
    let (mut lapce, expand) = a_folded_diff();
    let (x, y) = expand.center().into();
    let text_y = expand.y0 + 3.0 * expand.height();
    let length = |lapce: &mut Lapce| {
        let [down, _] = wheel_scrolls_by(lapce, x, text_y, [-1000.0, 1000.0]);
        down
    };
    let folded = length(&mut lapce);
    lapce.click_at(x, y);
    lapce.settle();
    let expanded = length(&mut lapce);
    assert!(expanded > folded + 20.0, "{folded} then {expanded}");
}

fn a_narrow_settings_list_does_not_scroll_sideways() {
    let mut lapce = Lapce::start(Fixture::new());
    resized_window_layout(&mut lapce, NARROW.0, NARROW.1);
    let ((x, y, w, h), before) = settings_list(&mut lapce);
    let first_x = |nodes: &[String]| bounds(&nodes[0]).unwrap().0;
    let (cx, cy) = (x + w / 2.0, y + h / 2.0);
    turn_wheel(&lapce, cx, cy, -20.0, 0.0);
    lapce.settle();
    let outline = lapce.snapshot();
    let after: Vec<String> = nodes(&outline)
        .filter(|node| node_id(node) == node_id(&before[0]))
        .map(str::to_string)
        .collect();
    assert_eq!(
        first_x(&after),
        first_x(&before),
        "a sideways wheel over the list leaves it where it was"
    );
}

fn settings_controls_keep_their_widths_where_they_fit() {
    let mut lapce = Lapce::start(Fixture::new());
    let ((_, _, w, _), nodes) = settings_list(&mut lapce);
    assert!(w >= 400.0, "the list is at its 400 px cap: {w}");
    let input = nodes
        .iter()
        .find(|node| node.starts_with("TextInput value=\"monospace\""))
        .and_then(|node| bounds(node))
        .expect("the editor font family input");
    assert!(
        (input.2 - 300.0).abs() < 0.5,
        "a text input is 300 px: {input:?}"
    );
    let outline = lapce.snapshot();
    let (left, right) = color_theme_dropdown(&outline);
    assert!(
        (right - left - 250.0).abs() < 0.5,
        "a dropdown box is 250 px: {left} to {right}"
    );
    let (list_left, list_right) = open_color_theme_list(&mut lapce);
    assert!(
        (list_right - list_left - 250.0).abs() < 0.5,
        "an open dropdown list is 250 px: {list_left} to {list_right}"
    );
}

fn an_open_settings_dropdown_list_is_as_wide_as_its_box() {
    let mut lapce = Lapce::start(Fixture::new());
    resized_window_layout(&mut lapce, NARROW.0, NARROW.1);
    settings_list(&mut lapce);
    let (list_left, list_right) = open_color_theme_list(&mut lapce);
    let outline = lapce.snapshot();
    let (left, right) = color_theme_dropdown(&outline);
    assert!(
        ((list_right - list_left) - (right - left)).abs() < 0.5,
        "the open list, {list_left} to {list_right}, is as wide as its box, {left} to {right}"
    );
}

/// Whether no channel of `a` and `b` is more than 3 apart.
pub fn close(a: [u8; 3], b: [u8; 3]) -> bool {
    a.iter().zip(b).all(|(a, b)| a.abs_diff(b) <= 3)
}

/// The theme's colour `name`, its alpha times `strength`, over `under`.
pub fn theme_colour_over(
    lapce: &Lapce,
    name: &'static str,
    strength: f32,
    under: [u8; 3],
) -> [u8; 3] {
    use floem::reactive::SignalGet;
    let colour = read_first_tab(lapce, move |tab| {
        tab.common.config.get_untracked().color(name)
    });
    let [r, g, b, a] = colour.multiply_alpha(strength).components;
    let mix = |c: f32, under: u8| {
        (c * a * 255.0 + f32::from(under) * (1.0 - a)).round() as u8
    };
    [mix(r, under[0]), mix(g, under[1]), mix(b, under[2])]
}

/// A vertical scroll bar's handle at rest, in a screenshot.
#[derive(Clone, Copy, Debug)]
struct HandleBox {
    /// Its leftmost, top and bottom pixels, where it is one colour.
    left: usize,
    top: usize,
    bottom: usize,
    /// A pixel inside it, and the colour the handle lies on there.
    middle: (f64, f64),
    under: [u8; 3],
}

/// The handle of the vertical scroll bar of the scroll view with these bounds, found down the
/// middle of the bar's place. Text under the handle would break it up.
fn vertical_handle(
    lapce: &mut Lapce,
    what: &str,
    (x, y, w, h): (f64, f64, f64, f64),
) -> HandleBox {
    use lapce_app::config::color::LapceColor;
    let image = Screenshot::take(lapce);
    let bar = x + w - 5.0;
    let beside = x + w - 14.0;
    let mut rests: Vec<([u8; 3], [u8; 3])> = Vec::new();
    let mut runs: Vec<(usize, usize)> = Vec::new();
    for py in y.ceil() as usize..(y + h) as usize {
        let Some(under) = image.at(beside, py as f64) else {
            break;
        };
        let rest = match rests.iter().find(|(of, _)| *of == under) {
            Some((_, rest)) => *rest,
            None => {
                let rest = theme_colour_over(
                    lapce,
                    LapceColor::LAPCE_SCROLL_BAR,
                    1.0,
                    under,
                );
                rests.push((under, rest));
                rest
            }
        };
        if !close(image.at(bar, py as f64).unwrap(), rest) {
            continue;
        }
        match runs.last_mut() {
            Some((_, bottom)) if *bottom + 1 == py => *bottom = py,
            _ => runs.push((py, py)),
        }
    }
    let (top, bottom) = runs
        .into_iter()
        .max_by_key(|(top, bottom)| bottom - top)
        .unwrap_or_else(|| panic!("{what}: no handle in {x},{y} {w}x{h}"));
    assert!(
        bottom >= top + 10,
        "{what}: the handle is only {top} to {bottom} in {x},{y} {w}x{h}"
    );
    let middle = (bar.round(), ((top + bottom) / 2) as f64);
    let colour = image.at(middle.0, middle.1).unwrap();
    let left = (0..=middle.0 as usize)
        .rev()
        .take_while(|px| image.at(*px as f64, middle.1) == Some(colour))
        .last()
        .unwrap();
    HandleBox {
        left,
        top,
        bottom,
        middle,
        under: image.at(beside, middle.1).unwrap(),
    }
}

/// The bounds of the last scroll view in the outline that holds the node `role_and_name`.
fn scroll_view_of(outline: &str, role_and_name: &str) -> (f64, f64, f64, f64) {
    let id = find_node(outline, role_and_name).and_then(node_id);
    nodes(outline)
        .filter(|node| node.starts_with("ScrollView"))
        .filter(|scroll| {
            subtree(outline, scroll)
                .is_some_and(|inside| inside.iter().any(|n| node_id(n) == id))
        })
        .last()
        .and_then(bounds)
        .unwrap_or_else(|| panic!("no scroll view of {role_and_name}:\n{outline}"))
}

/// A folder and a list of themes that both need scrolling.
fn long_lists() -> Fixture {
    (1..=80)
        .fold(Fixture::new(), |fixture, n| {
            fixture.file(&format!("file-{n:02}.txt"), "")
        })
        .themes(20)
}

/// The scroll view of the file explorer, which Lapce starts with, in [`long_lists`]' folder. It is
/// scrolled past the folder's path, which would show under the handle.
fn long_file_explorer(lapce: &mut Lapce) -> (f64, f64, f64, f64) {
    lapce.wait_for("the files show", |o| o.contains("file-05.txt"));
    lapce.settle();
    let explorer = scroll_view_of(&lapce.snapshot(), "TreeItem \"file-05.txt\"");
    let (x, y, w, h) = explorer;
    turn_wheel(lapce, x + w / 2.0, y + h / 2.0, 0.0, -10.0);
    move_pointer(lapce, x + w + 200.0, y);
    lapce.settle();
    explorer
}

fn scroll_bar_handles_have_round_corners() {
    let mut lapce = Lapce::start(long_lists());
    let explorer = long_file_explorer(&mut lapce);
    let mut square = Vec::new();
    let mut check = |lapce: &mut Lapce, what: &str, at| {
        let handle = vertical_handle(lapce, what, at);
        let image = Screenshot::take(lapce);
        // The left corners only: a dropdown's own round border cuts the handle's right ones.
        for py in [handle.top, handle.bottom] {
            let corner = image.at(handle.left as f64, py as f64).unwrap();
            let middle = image.at(handle.middle.0, handle.middle.1).unwrap();
            if corner[0].abs_diff(handle.under[0]) >= corner[0].abs_diff(middle[0]) {
                square.push(format!(
                    "{what}: the corner {},{py} is {corner:?}, the middle {middle:?}, {handle:?}",
                    handle.left
                ));
            }
        }
    };
    check(&mut lapce, "the file explorer", explorer);
    lapce.press_command_key("p", &["shift"]);
    lapce.settle();
    let outline = lapce.snapshot();
    let palette = nodes(&outline)
        .filter(|node| node.starts_with("ScrollView"))
        .last()
        .and_then(bounds)
        .expect("the palette's list");
    check(&mut lapce, "the palette", palette);
    lapce.press_key("Escape", &[]);
    lapce.settle();
    // Until the window's size changes, a dropdown opens left of it.
    resized_window_layout(&mut lapce, 1000, 700);
    lapce.run_command("Open Settings");
    lapce.settle();
    open_color_theme_list(&mut lapce);
    let list = lapce.node_bounds("ListBox \"Core: Color Theme\"");
    check(&mut lapce, "the settings dropdown", list);
    assert!(square.is_empty(), "{}", square.join("\n"));
}

fn a_scroll_bar_handle_changes_colour_under_the_pointer_in_a_dark_theme() {
    a_handle_changes_colour_under_the_pointer("Lapce Dark");
}

fn a_scroll_bar_handle_changes_colour_under_the_pointer_in_a_light_theme() {
    a_handle_changes_colour_under_the_pointer("Lapce Light");
}

fn a_handle_changes_colour_under_the_pointer(theme: &str) {
    use lapce_app::config::color::LapceColor;
    let settings = format!("[core]\ncolor-theme = \"{theme}\"\n");
    let mut lapce = Lapce::start(long_lists().settings(&settings));
    let explorer = long_file_explorer(&mut lapce);
    let handle = vertical_handle(&mut lapce, theme, explorer);
    let (x, y) = handle.middle;
    // Not over a file, whose row lights up under the handle too.
    let away = (x + 200.0, y);
    let rest =
        theme_colour_over(&lapce, LapceColor::LAPCE_SCROLL_BAR, 1.0, handle.under);
    let lit =
        theme_colour_over(&lapce, LapceColor::EDITOR_FOREGROUND, 0.5, handle.under);
    assert!(!close(rest, lit), "{rest:?} and {lit:?}");
    let after = |lapce: &mut Lapce, millis: u64| {
        // Headless Lapce's clock stands still, so the change of colour runs only as far as this.
        lapce.with_headless(move |lapce| {
            lapce.app.advance_clock(Duration::from_millis(millis))
        });
        lapce.settle();
        Screenshot::take(lapce).at(x, y).unwrap()
    };
    let turns = |lapce: &mut Lapce, when: &str, expected: [u8; 3]| {
        let found = after(lapce, 1000);
        assert!(
            close(found, expected),
            "{when}: {found:?}, not {expected:?}"
        );
    };
    turns(&mut lapce, "at rest", rest);
    move_pointer(&lapce, x, y);
    let halfway = after(&mut lapce, 150);
    assert!(
        !close(halfway, rest) && !close(halfway, lit),
        "halfway from {rest:?} to {lit:?}: {halfway:?}"
    );
    turns(&mut lapce, "under the pointer", lit);
    move_pointer(&lapce, away.0, away.1);
    turns(&mut lapce, "left again", rest);
    lapce.pointer_down("primary", x, y);
    turns(&mut lapce, "pressed", lit);
    move_pointer(&lapce, away.0, away.1);
    turns(&mut lapce, "dragged from beside it", lit);
    lapce.pointer_up("primary", away.0, away.1);
    turns(&mut lapce, "let go", rest);
}

fn a_server_message_cut_inside_a_string_waits_for_its_end() {
    a_cut_server_message_waits_for_its_end("{\"text\":\"th".len());
}

fn a_server_message_cut_inside_a_character_waits_for_its_end() {
    a_cut_server_message_waits_for_its_end("{\"text\":\"th\u{e9}".len() - 1);
}

/// Reads the server's record with its second message written up to byte `cut`, then whole.
fn a_cut_server_message_waits_for_its_end(cut: usize) {
    let fixture = Fixture::new();
    let first = json!({ "text": "one" });
    let second = json!({ "text": "th\u{e9}" });
    let finished = format!("{first}\n");
    let whole = format!("{finished}{second}\n");
    fixture.write_server_record(&whole.as_bytes()[..finished.len() + cut]);
    assert_eq!(fixture.server_received(), [first.clone()], "while written");
    fixture.write_server_record(whole.as_bytes());
    assert_eq!(fixture.server_received(), [first, second], "once written");
}

fn a_finished_server_message_that_is_not_json_fails_the_test() {
    let fixture = Fixture::new();
    assert_eq!(fixture.server_received(), [json!(null); 0], "no record yet");
    fixture.write_server_record(b"{\"text\":\"one\n");
    let read = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        fixture.server_received()
    }));
    assert!(read.is_err(), "{read:?}");
}

/// The label of `name` on its tab once its file is gone.
fn gone(name: &str) -> String {
    format!("Label value=\"{name} (deleted)\"")
}

/// An editor's state, as far as a deletion must leave it alone.
#[derive(Clone, Debug, PartialEq)]
pub struct OpenEditor {
    pub text: String,
    caret: usize,
    changed: bool,
}

/// The editors on `name` that are tabs, in no order.
pub fn editors_on(lapce: &Lapce, name: &str) -> Vec<OpenEditor> {
    let name = name.to_string();
    read_first_tab(lapce, move |tab| {
        use floem::reactive::{SignalGet, SignalWith};
        use lapce_app::editor_tab::EditorTabChild;
        let main_split = &tab.main_split;
        let mut found = Vec::new();
        for editor_tab in main_split.editor_tabs.get_untracked().values() {
            for (_, _, child) in editor_tab.get_untracked().children {
                let EditorTabChild::Editor(id) = child else {
                    continue;
                };
                let Some(editor) = main_split.editors.editor_untracked(id) else {
                    continue;
                };
                let doc = editor.doc();
                let is_it = doc.content.with_untracked(|content| {
                    content.path().is_some_and(|path| path.ends_with(&name))
                });
                if is_it {
                    found.push(OpenEditor {
                        text: doc.buffer.with_untracked(|b| b.to_string()),
                        caret: editor.cursor().with_untracked(|c| c.offset()),
                        changed: !doc.is_pristine(),
                    });
                }
            }
        }
        found
    })
}

/// Waits until Lapce has acted on the deletion of `name`, in whatever way.
fn wait_deleted(lapce: &mut Lapce, name: &str) {
    let (gone, label) = (gone(name), format!("Label value=\"{name}\""));
    lapce.wait_for(&format!("{name} seen as deleted"), |o| {
        has_node(o, &gone) || has_node(o, "AlertDialog") || !has_node(o, &label)
    });
}

/// Saves a document that no editor has to show, and asks if it must.
fn save_doc(doc: &lapce_app::doc::Doc) {
    use lapce_app::doc::SaveBy;
    use lapce_rpc::disk::Overwrite;
    fn again(doc: lapce_app::doc::Doc) -> SaveBy {
        SaveBy::Person(std::rc::Rc::new(move |over, after| {
            doc.write(again(doc.clone()), over, after)
        }))
    }
    doc.write(again(doc.clone()), Overwrite::Nothing, Box::new(|| {}));
}

/// Types at the start of the active editor's text.
pub fn type_unsaved(lapce: &mut Lapce, text: &str) {
    lapce.focus_editor();
    with_first_tab(lapce, |tab| {
        use floem::reactive::{SignalGet, SignalUpdate};
        use lapce_core::cursor::CursorAffinity;
        let editor = tab.main_split.active_editor.get_untracked().unwrap();
        editor.cursor().update(|cursor| {
            cursor.set_offset(0, CursorAffinity::Backward, false, false)
        });
    });
    lapce.type_text(text);
    lapce.settle();
}

pub fn save(lapce: &mut Lapce) {
    lapce.focus_editor();
    lapce.press_command_key("s", &[]);
    lapce.settle();
}

pub fn on_disk(lapce: &Lapce, name: &str) -> Option<String> {
    std::fs::read_to_string(lapce.fixture.workspace().join(name)).ok()
}

/// Waits until `name` is on disk with `text` and its tab has no mark.
pub fn wait_saved(lapce: &mut Lapce, name: &str, text: &str) {
    let path = lapce.fixture.workspace().join(name);
    lapce.wait_until(&format!("{name} on disk with {text:?}"), || {
        std::fs::read_to_string(&path).is_ok_and(|found| found == text)
    });
    let gone = gone(name);
    lapce.wait_for(&format!("{name} without its mark"), |o| !has_node(o, &gone));
}

pub fn assert_nothing_asked(lapce: &mut Lapce) {
    let outline = lapce.snapshot();
    assert!(
        !has_node(&outline, "AlertDialog"),
        "nothing is asked; outline:\n{outline}"
    );
}

/// a.txt in two splits, active, and b.txt beside it in one.
fn a_in_two_splits_beside_b() -> Lapce {
    let mut lapce = Lapce::start(two_files());
    open_confirmed(&mut lapce, "b.txt");
    open_confirmed(&mut lapce, "a.txt");
    lapce.run_command("Split Vertical");
    lapce
}

fn a_deleted_file_with_no_unsaved_text_keeps_its_tabs_and_their_neighbours() {
    let mut lapce = a_in_two_splits_beside_b();
    let before = (editors_on(&lapce, "a.txt"), editors_on(&lapce, "b.txt"));
    assert_eq!((before.0.len(), before.1.len()), (2, 1), "a.txt and b.txt");
    std::fs::remove_file(lapce.fixture.workspace().join("a.txt")).unwrap();
    wait_deleted(&mut lapce, "a.txt");
    assert_nothing_asked(&mut lapce);
    assert_eq!(
        (editors_on(&lapce, "a.txt"), editors_on(&lapce, "b.txt")),
        before,
        "the tabs of a.txt and b.txt"
    );
    // Each on its tab and in Open Editors.
    assert_eq!(count_nodes(&lapce.snapshot(), &gone("a.txt")), 4);
    // With nothing unsaved the tab closes without a question.
    close_focused_editor(&mut lapce);
    assert_nothing_asked(&mut lapce);
    assert_eq!(editors_on(&lapce, "a.txt").len(), 1);
}

fn a_deleted_file_with_unsaved_text_keeps_its_tabs_and_their_undo() {
    let mut lapce = a_in_two_splits_beside_b();
    type_unsaved(&mut lapce, "NEW ");
    let before = (editors_on(&lapce, "a.txt"), editors_on(&lapce, "b.txt"));
    std::fs::remove_file(lapce.fixture.workspace().join("a.txt")).unwrap();
    wait_deleted(&mut lapce, "a.txt");
    assert_nothing_asked(&mut lapce);
    let after = (editors_on(&lapce, "a.txt"), editors_on(&lapce, "b.txt"));
    assert_eq!(after, before, "the tabs of a.txt and b.txt");
    assert!(
        after
            .0
            .iter()
            .all(|e| e.changed && e.text.starts_with("NEW "))
    );
    // Each on its tab and in Open Editors.
    assert_eq!(count_nodes(&lapce.snapshot(), &gone("a.txt")), 4);
    lapce.focus_editor();
    lapce.press_command_key("z", &[]);
    lapce.settle();
    let undone = editors_on(&lapce, "a.txt");
    assert!(
        undone.iter().all(|e| e.text == "alpha\n" && !e.changed),
        "after one undo: {undone:?}"
    );
}

fn saving_a_deleted_file_writes_it_again() {
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    open_confirmed(&mut lapce, "a.txt");
    type_unsaved(&mut lapce, "NEW ");
    let path = lapce.fixture.workspace().join("a.txt");
    std::fs::remove_file(&path).unwrap();
    wait_deleted(&mut lapce, "a.txt");
    save(&mut lapce);
    wait_saved(&mut lapce, "a.txt", "NEW alpha\n");
    assert!(!editors_on(&lapce, "a.txt")[0].changed);
    // With no unsaved text too.
    std::fs::remove_file(&path).unwrap();
    wait_deleted(&mut lapce, "a.txt");
    save(&mut lapce);
    wait_saved(&mut lapce, "a.txt", "NEW alpha\n");
    // Lapce watches the new file.
    std::fs::write(&path, "theirs\n").unwrap();
    lapce.wait_for("the other program's text", |o| {
        has_node(o, "MultilineTextInput value=\"theirs\\n\"")
    });
}

fn saving_a_file_whose_folder_was_deleted_writes_both_again() {
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    let folder = lapce.fixture.workspace().join("one/two");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("deep.txt"), "deep\n").unwrap();
    open_path(&mut lapce, folder.join("deep.txt"));
    std::fs::remove_dir_all(folder.parent().unwrap()).unwrap();
    wait_deleted(&mut lapce, "deep.txt");
    save(&mut lapce);
    wait_saved(&mut lapce, "one/two/deep.txt", "deep\n");
    assert!(!has_node(&lapce.snapshot(), &gone("deep.txt")));
}

fn a_deleted_file_outside_the_workspace_is_watched_again_once_saved() {
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    let outside = tempfile::tempdir().unwrap();
    let path = outside.path().join("folder/out.txt");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, "out\n").unwrap();
    open_path(&mut lapce, path.clone());
    // macOS reports nothing of a file that goes at once with its folder.
    std::fs::remove_file(&path).unwrap();
    wait_deleted(&mut lapce, "out.txt");
    std::fs::remove_dir(path.parent().unwrap()).unwrap();
    save(&mut lapce);
    let written = path.clone();
    lapce.wait_until("out.txt on disk", || written.exists());
    lapce.wait_for("no mark", |o| !has_node(o, &gone("out.txt")));
    std::fs::write(&path, "theirs\n").unwrap();
    lapce.wait_for("the other program's text", |o| {
        has_node(o, "MultilineTextInput value=\"theirs\\n\"")
    });
    // Deleted and put back by another program, with its folder.
    std::fs::remove_file(&path).unwrap();
    wait_deleted(&mut lapce, "out.txt");
    // Windows tells the watch of a folder nothing of that folder's own deletion.
    if cfg!(not(windows)) {
        std::fs::remove_dir(path.parent().unwrap()).unwrap();
    }
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, "back\n").unwrap();
    lapce.wait_for("the text that came back", |o| {
        has_node(o, "MultilineTextInput value=\"back\\n\"")
            && !has_node(o, &gone("out.txt"))
    });
}

fn a_file_outside_the_workspace_that_is_replaced_twice_is_read_twice() {
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    let outside = tempfile::tempdir().unwrap();
    let path = outside.path().join("out.txt");
    std::fs::write(&path, "out\n").unwrap();
    open_path(&mut lapce, path.clone());
    let shows = |lapce: &mut Lapce, text: &str| {
        let node = format!("MultilineTextInput value={text:?}");
        lapce.wait_for(text, |o| {
            has_node(o, &node) && !has_node(o, &gone("out.txt"))
        });
    };
    // Too fast for the deletion to be seen.
    for text in ["one\n", "two\n"] {
        std::fs::remove_file(&path).unwrap();
        std::fs::write(&path, text).unwrap();
        shows(&mut lapce, text);
    }
    for text in ["three\n", "four\n"] {
        let new = outside.path().join("new");
        std::fs::write(&new, text).unwrap();
        std::fs::rename(&new, &path).unwrap();
        shows(&mut lapce, text);
    }
}

/// Opens `path` in the active editor tab, on disk or not.
fn open_path(lapce: &mut Lapce, path: std::path::PathBuf) {
    lapce.settle();
    with_first_tab(lapce, move |tab| {
        use lapce_app::command::InternalCommand;
        tab.common
            .internal_command
            .send(InternalCommand::OpenFile { path });
    });
    lapce.focus_editor();
    lapce.go_to_location();
}

/// Deletes a.txt with unsaved text, closes its tab, answers `button`, then saves b.txt, which has
/// unsaved text too, and starts Lapce again.
fn close_a_deleted_file_and_answer(button: &str) -> (Lapce, usize) {
    let mut lapce = Lapce::start(two_files());
    open_confirmed(&mut lapce, "b.txt");
    type_unsaved(&mut lapce, "OTHER ");
    open_confirmed(&mut lapce, "a.txt");
    type_unsaved(&mut lapce, "NEW ");
    std::fs::remove_file(lapce.fixture.workspace().join("a.txt")).unwrap();
    wait_deleted(&mut lapce, "a.txt");
    if !has_node(&lapce.snapshot(), "AlertDialog") {
        lapce.press_command_key("w", &[]);
        lapce.settle();
    }
    lapce.wait_for("the question", |o| has_node(o, "AlertDialog"));
    lapce.click_node(&format!("Label value=\"{button}\""));
    lapce.settle();
    if button == "Save" {
        wait_saved(&mut lapce, "a.txt", "NEW alpha\n");
    }
    assert_nothing_asked(&mut lapce);
    let left = editors_on(&lapce, "a.txt").len();
    with_first_tab(&mut lapce, |tab| {
        use floem::reactive::SignalWith;
        let docs = &tab.main_split.docs;
        let doc = docs.with_untracked(|docs| {
            let found = docs.iter().find(|(path, _)| path.ends_with("b.txt"));
            found.expect("b.txt's document").1.clone()
        });
        save_doc(&doc);
    });
    wait_saved(&mut lapce, "b.txt", "OTHER beta\n");
    let fixture = lapce.fixture.clone();
    drop(lapce);
    let mut lapce = Lapce::start(fixture);
    lapce.settle();
    (lapce, left)
}

fn closing_a_deleted_file_and_saving_it_writes_and_closes_it() {
    let (lapce, left) = close_a_deleted_file_and_answer("Save");
    assert_eq!(left, 0, "the tab is closed");
    assert_eq!(on_disk(&lapce, "a.txt").as_deref(), Some("NEW alpha\n"));
}

fn closing_a_deleted_file_without_saving_closes_it() {
    let (lapce, left) = close_a_deleted_file_and_answer("Don't Save");
    assert_eq!(left, 0, "the tab is closed");
    assert_eq!(on_disk(&lapce, "a.txt"), None);
}

fn cancelling_the_close_of_a_deleted_file_keeps_it_over_a_restart() {
    let (mut lapce, left) = close_a_deleted_file_and_answer("Cancel");
    assert_eq!(left, 1, "the tab stays");
    assert_eq!(on_disk(&lapce, "a.txt"), None);
    lapce.wait_for("a.txt's mark after the restart", |o| {
        has_node(o, &gone("a.txt"))
    });
    let restored = editors_on(&lapce, "a.txt");
    let expected = OpenEditor {
        text: "NEW alpha\n".to_string(),
        caret: 4,
        changed: true,
    };
    assert_eq!(restored, [expected]);
}

/// The label of `name` on its tab once its file has changed to what its text does not come from.
fn changed(name: &str) -> String {
    format!("Label value=\"{name} (changed on disk)\"")
}

fn asks(outline: &str, name: &str) -> bool {
    let question =
        format!("AlertDialog \"{name} has changed on disk. Overwrite it?\"");
    has_node(outline, &question) && has_warning(outline)
}

/// Whether the question has the sign that something can be lost.
pub fn has_warning(outline: &str) -> bool {
    nodes(outline).any(|node| node.starts_with("Image") && node.contains(" 50x50"))
}

fn write_on_disk(lapce: &Lapce, name: &str, text: impl AsRef<[u8]>) {
    std::fs::write(lapce.fixture.workspace().join(name), text).unwrap();
}

fn wait_marked(lapce: &mut Lapce, name: &str) {
    lapce.wait_for(&format!("{name} marked as changed on disk"), |o| {
        has_node(o, &changed(name))
    });
}

/// Saves the active file, which has to be asked about, and gives `answer`.
fn save_and_answer(lapce: &mut Lapce, name: &str, answer: &str) {
    save(lapce);
    lapce.wait_for("the question", |o| asks(o, name));
    give_answer(lapce, answer);
}

pub fn give_answer(lapce: &mut Lapce, answer: &str) {
    lapce.click_node(&format!("Label value=\"{answer}\""));
    lapce.settle();
}

/// Saves the active file, which must not be asked about, and checks that the disk has its text.
fn save_unasked(lapce: &mut Lapce, name: &str) {
    save(lapce);
    let outline = lapce.snapshot();
    assert!(!has_node(&outline, "AlertDialog"), "asked; {outline}");
    let text = active_editor_text(lapce);
    assert_eq!(on_disk(lapce, name), Some(text), "{name} on disk");
    assert!(!has_node(&outline, &changed(name)), "{outline}");
}

/// a.txt with "MINE " typed before its text, and `theirs` on disk since, which Lapce has heard of.
fn unsaved_and_changed(theirs: &str) -> Lapce {
    let mut lapce = Lapce::start(two_files());
    open_confirmed(&mut lapce, "a.txt");
    type_unsaved(&mut lapce, "MINE ");
    write_on_disk(&lapce, "a.txt", theirs);
    wait_marked(&mut lapce, "a.txt");
    lapce
}

fn unsaved_text_stays_and_is_marked_as_its_file_changes() {
    let mut lapce = Lapce::start(two_files());
    open_confirmed(&mut lapce, "a.txt");
    lapce.run_command("Split Vertical");
    // Without unsaved text the tabs take the new text.
    write_from_outside(&mut lapce, "a.txt", "one\n");
    assert!(!has_node(&lapce.snapshot(), &changed("a.txt")));
    type_unsaved(&mut lapce, "MINE ");
    let before = editors_on(&lapce, "a.txt");
    assert_eq!(before.len(), 2);
    write_on_disk(&lapce, "a.txt", "two\n");
    wait_marked(&mut lapce, "a.txt");
    // Each on its tab and in Open Editors.
    assert_eq!(count_nodes(&lapce.snapshot(), &changed("a.txt")), 4);
    assert_nothing_asked(&mut lapce);
    assert_eq!(editors_on(&lapce, "a.txt"), before);
    // The text it comes from is there again.
    write_on_disk(&lapce, "a.txt", "one\n");
    lapce.wait_for("no mark", |o| !has_node(o, &changed("a.txt")));
    assert_eq!(editors_on(&lapce, "a.txt"), before);
    save_unasked(&mut lapce, "a.txt");
}

fn overwriting_a_changed_file_writes_lapces_text() {
    let mut lapce = unsaved_and_changed("theirs\n");
    save_and_answer(&mut lapce, "a.txt", "Overwrite");
    wait_saved(&mut lapce, "a.txt", "MINE alpha\n");
    assert!(!has_node(&lapce.snapshot(), &changed("a.txt")));
    assert!(!editors_on(&lapce, "a.txt")[0].changed);
    type_unsaved(&mut lapce, "x");
    save_unasked(&mut lapce, "a.txt");
}

fn using_the_disks_text_takes_one_undo_to_bring_lapces_back() {
    let mut lapce = unsaved_and_changed("theirs\n");
    save_and_answer(&mut lapce, "a.txt", "Use the disk's text");
    assert!(!has_node(&lapce.snapshot(), &changed("a.txt")));
    let editor = editors_on(&lapce, "a.txt").remove(0);
    assert_eq!((editor.text.as_str(), editor.changed), ("theirs\n", false));
    assert_eq!(on_disk(&lapce, "a.txt").as_deref(), Some("theirs\n"));
    lapce.focus_editor();
    lapce.press_command_key("z", &[]);
    lapce.settle();
    let editor = editors_on(&lapce, "a.txt").remove(0);
    assert_eq!(
        (editor.text.as_str(), editor.changed),
        ("MINE alpha\n", true)
    );
    // The person has seen the other text.
    save_unasked(&mut lapce, "a.txt");
}

fn cancelling_the_question_leaves_both_texts() {
    let mut lapce = unsaved_and_changed("theirs\n");
    for _ in 0..2 {
        save_and_answer(&mut lapce, "a.txt", "Cancel");
        assert_nothing_asked(&mut lapce);
        assert_eq!(on_disk(&lapce, "a.txt").as_deref(), Some("theirs\n"));
        let editor = editors_on(&lapce, "a.txt").remove(0);
        assert_eq!(
            (editor.text.as_str(), editor.changed),
            ("MINE alpha\n", true)
        );
        assert!(has_node(&lapce.snapshot(), &changed("a.txt")));
    }
}

fn a_second_change_while_the_question_stands_is_asked_about_too() {
    let mut lapce = unsaved_and_changed("theirs\n");
    save(&mut lapce);
    lapce.wait_for("the question", |o| asks(o, "a.txt"));
    write_on_disk(&lapce, "a.txt", "theirs again\n");
    give_answer(&mut lapce, "Overwrite");
    lapce.wait_for("the question again", |o| asks(o, "a.txt"));
    assert_eq!(on_disk(&lapce, "a.txt").as_deref(), Some("theirs again\n"));
    give_answer(&mut lapce, "Overwrite");
    wait_saved(&mut lapce, "a.txt", "MINE alpha\n");
}

fn a_change_that_lapce_has_not_heard_of_is_asked_about() {
    let mut lapce = Lapce::start(two_files());
    open_confirmed(&mut lapce, "a.txt");
    for (n, ms) in [0, 30, 100].into_iter().enumerate() {
        type_unsaved(&mut lapce, "x");
        let theirs = format!("theirs {n}\n");
        write_on_disk(&lapce, "a.txt", &theirs);
        std::thread::sleep(Duration::from_millis(ms));
        save(&mut lapce);
        lapce.wait_for("the question", |o| asks(o, "a.txt"));
        assert_eq!(on_disk(&lapce, "a.txt"), Some(theirs), "{ms} ms before");
        give_answer(&mut lapce, "Overwrite");
        let text = active_editor_text(&lapce);
        wait_saved(&mut lapce, "a.txt", &text);
    }
}

fn a_change_under_the_old_time_is_asked_about() {
    let mut lapce = Lapce::start(two_files());
    open_confirmed(&mut lapce, "a.txt");
    let path = lapce.fixture.workspace().join("a.txt");
    let time = std::fs::metadata(&path).unwrap().modified().unwrap();
    std::fs::write(&path, "omega\n").unwrap();
    let file = std::fs::File::options().write(true).open(&path).unwrap();
    file.set_modified(time).unwrap();
    drop(file);
    type_unsaved(&mut lapce, "MINE ");
    save_and_answer(&mut lapce, "a.txt", "Cancel");
    assert_eq!(on_disk(&lapce, "a.txt").as_deref(), Some("omega\n"));
    // No report comes of it, so the refusal has set the mark.
    assert!(has_node(&lapce.snapshot(), &changed("a.txt")), "marked");
}

/// Only a check at the save itself can find it: macOS says nothing until the writer closes the file.
fn a_file_its_writer_holds_open_is_asked_about() {
    use std::io::Write;
    let mut lapce = Lapce::start(two_files());
    open_confirmed(&mut lapce, "a.txt");
    type_unsaved(&mut lapce, "MINE ");
    let path = lapce.fixture.workspace().join("a.txt");
    let mut log = std::fs::File::options().append(true).open(path).unwrap();
    writeln!(log, "a line").unwrap();
    log.flush().unwrap();
    save_and_answer(&mut lapce, "a.txt", "Cancel");
    assert_eq!(on_disk(&lapce, "a.txt").as_deref(), Some("alpha\na line\n"));
}

fn an_undo_under_the_mark_does_not_take_the_disks_text() {
    let mut lapce = unsaved_and_changed("theirs\n");
    lapce.focus_editor();
    lapce.press_command_key("z", &[]);
    lapce.settle();
    write_on_disk(&lapce, "a.txt", "theirs again\n");
    lapce.never(Duration::from_secs(1), "", || false);
    assert!(
        has_node(&lapce.snapshot(), &changed("a.txt")),
        "the mark stays"
    );
    let editor = editors_on(&lapce, "a.txt").remove(0);
    assert_eq!((editor.text.as_str(), editor.changed), ("alpha\n", false));
    save_and_answer(&mut lapce, "a.txt", "Cancel");
    lapce.focus_editor();
    lapce.press_command_key("z", &["shift"]);
    lapce.settle();
    assert_eq!(
        active_editor_text(&lapce),
        "MINE alpha\n",
        "the redo is there"
    );
}

fn a_disk_that_has_lapces_text_already_is_not_asked_about() {
    let mut lapce = Lapce::start(two_files());
    open_confirmed(&mut lapce, "a.txt");
    type_unsaved(&mut lapce, "MINE ");
    write_on_disk(&lapce, "a.txt", "MINE alpha\n");
    save_unasked(&mut lapce, "a.txt");
    assert!(!editors_on(&lapce, "a.txt")[0].changed);
}

fn autosave_neither_writes_nor_asks_over_a_changed_file() {
    let mut lapce = Lapce::start(autosaving(two_files()));
    open_confirmed(&mut lapce, "a.txt");
    // Due before the change can have been reported.
    type_unsaved(&mut lapce, "MINE ");
    write_on_disk(&lapce, "a.txt", "theirs\n");
    pass_autosaves(&mut lapce);
    wait_marked(&mut lapce, "a.txt");
    type_unsaved(&mut lapce, "x");
    pass_autosaves(&mut lapce);
    assert_nothing_asked(&mut lapce);
    assert!(messages(&lapce).is_empty(), "{:?}", messages(&lapce));
    assert_eq!(on_disk(&lapce, "a.txt").as_deref(), Some("theirs\n"));
    save_and_answer(&mut lapce, "a.txt", "Overwrite");
    wait_saved(&mut lapce, "a.txt", "xMINE alpha\n");
    type_unsaved(&mut lapce, "y");
    pass_autosaves(&mut lapce);
    wait_saved(&mut lapce, "a.txt", "yxMINE alpha\n");
}

fn save_all_names_the_files_it_leaves_out() {
    let mut lapce = Lapce::start(two_files().file("c.txt", "c\n"));
    for name in ["a.txt", "b.txt", "c.txt"] {
        open_confirmed(&mut lapce, name);
        type_unsaved(&mut lapce, "MINE ");
    }
    write_on_disk(&lapce, "a.txt", "theirs\n");
    write_on_disk(&lapce, "c.txt", "theirs\n");
    wait_marked(&mut lapce, "c.txt");
    // A pristine text under the mark is not saved either.
    lapce.focus_editor();
    lapce.press_command_key("z", &[]);
    lapce.settle();
    lapce.run_command("Save All Files");
    wait_saved(&mut lapce, "b.txt", "MINE beta\n");
    assert_nothing_asked(&mut lapce);
    let messages = messages(&lapce);
    assert_eq!(messages, ["Not saved, changed on disk: a.txt, c.txt"]);
    for name in ["a.txt", "c.txt"] {
        assert_eq!(on_disk(&lapce, name).as_deref(), Some("theirs\n"));
    }
}

fn close_a_changed_file_and_answer(answer: &str) -> (Option<String>, usize) {
    let mut lapce = unsaved_and_changed("theirs\n");
    close_focused_editor(&mut lapce);
    lapce.wait_for("the question at the close", |o| has_node(o, "AlertDialog"));
    give_answer(&mut lapce, "Save");
    lapce.wait_for("the question about the disk", |o| asks(o, "a.txt"));
    give_answer(&mut lapce, answer);
    assert_nothing_asked(&mut lapce);
    (on_disk(&lapce, "a.txt"), editors_on(&lapce, "a.txt").len())
}

fn closing_a_changed_file_and_overwriting_it_closes_the_tab() {
    let (disk, tabs) = close_a_changed_file_and_answer("Overwrite");
    assert_eq!((disk.as_deref(), tabs), (Some("MINE alpha\n"), 0));
}

fn closing_a_changed_file_and_using_the_disks_text_closes_the_tab() {
    let (disk, tabs) = close_a_changed_file_and_answer("Use the disk's text");
    assert_eq!((disk.as_deref(), tabs), (Some("theirs\n"), 0));
}

fn closing_a_changed_file_and_cancelling_keeps_the_tab() {
    let (disk, tabs) = close_a_changed_file_and_answer("Cancel");
    assert_eq!((disk.as_deref(), tabs), (Some("theirs\n"), 1));
}

/// Starts Lapce again on unsaved text, with `between` done to the folder while it is closed.
fn restart_with_unsaved(between: impl FnOnce(&Fixture)) -> Lapce {
    let mut lapce = Lapce::start(two_files());
    open_confirmed(&mut lapce, "a.txt");
    type_unsaved(&mut lapce, "MINE ");
    let fixture = lapce.fixture.clone();
    drop(lapce);
    between(&fixture);
    let mut lapce = Lapce::start(fixture);
    lapce.settle();
    assert_eq!(editors_on(&lapce, "a.txt")[0].text, "MINE alpha\n");
    lapce
}

fn a_file_changed_while_lapce_was_closed_is_asked_about() {
    let write = |f: &Fixture| {
        std::fs::write(f.workspace().join("a.txt"), "theirs\n").unwrap()
    };
    let mut lapce = restart_with_unsaved(write);
    assert!(has_node(&lapce.snapshot(), &changed("a.txt")), "marked");
    let mut lapce = {
        // The mark is there again after one more restart.
        let fixture = lapce.fixture.clone();
        drop(lapce);
        lapce = Lapce::start(fixture);
        lapce.settle();
        lapce
    };
    assert!(
        has_node(&lapce.snapshot(), &changed("a.txt")),
        "marked again"
    );
    save_and_answer(&mut lapce, "a.txt", "Overwrite");
    wait_saved(&mut lapce, "a.txt", "MINE alpha\n");
}

fn a_file_that_stayed_the_same_over_a_restart_is_not_asked_about() {
    let mut lapce = restart_with_unsaved(|fixture| {
        // Another time, the same bytes.
        std::fs::write(fixture.workspace().join("a.txt"), "alpha\n").unwrap();
    });
    save_unasked(&mut lapce, "a.txt");
}

fn an_untitled_file_saved_once_is_asked_about_after_a_restart() {
    let mut lapce = Lapce::start(two_files());
    open_an_untitled_file(&mut lapce);
    type_unsaved(&mut lapce, "NEW");
    save_untitled_as(&mut lapce, "z.txt");
    wait_saved(&mut lapce, "z.txt", "NEW");
    type_unsaved(&mut lapce, "MORE ");
    let fixture = lapce.fixture.clone();
    drop(lapce);
    std::fs::write(fixture.workspace().join("z.txt"), "theirs\n").unwrap();
    let mut lapce = Lapce::start(fixture);
    lapce.settle();
    assert!(has_node(&lapce.snapshot(), &changed("z.txt")), "marked");
    save_and_answer(&mut lapce, "z.txt", "Cancel");
    assert_eq!(on_disk(&lapce, "z.txt").as_deref(), Some("theirs\n"));
}

fn text_typed_after_a_save_is_restored_unmarked() {
    let mut lapce = Lapce::start(two_files());
    open_confirmed(&mut lapce, "a.txt");
    type_unsaved(&mut lapce, "ONE ");
    save_unasked(&mut lapce, "a.txt");
    type_unsaved(&mut lapce, "TWO ");
    let mut lapce = restart(lapce);
    assert_eq!(editors_on(&lapce, "a.txt")[0].text, "TWO ONE alpha\n");
    assert!(!has_node(&lapce.snapshot(), &changed("a.txt")), "marked");
    save_unasked(&mut lapce, "a.txt");
}

/// It gives no answer to a request it does not know, so the save would never go on.
fn an_older_proxy_is_not_asked_before_a_save_formats() {
    let mut lapce = Lapce::start(two_files());
    open_confirmed(&mut lapce, "a.txt");
    let goes_on = read_first_tab(&lapce, |tab| {
        use floem::reactive::SignalGet;
        use lapce_app::doc::SaveBy;
        use lapce_rpc::disk::Overwrite;
        let doc = tab.main_split.active_editor.get_untracked().unwrap().doc();
        // An older proxy does not say it.
        *doc.text_from.borrow_mut() = None;
        let went_on = std::rc::Rc::new(std::cell::Cell::new(false));
        let format = {
            let went_on = went_on.clone();
            move |_, _, _| went_on.set(true)
        };
        doc.check_before_format(
            SaveBy::Autosave,
            Overwrite::Nothing,
            Box::new(|| {}),
            format,
        );
        went_on.get()
    });
    assert!(goes_on, "waits for an answer");
}

fn a_session_of_an_older_lapce_has_no_mark() {
    let info = |more: serde_json::Value| {
        let mut info = json!({
            "content": { "File": { "path": "/a.txt", "read_only": false } },
            "unsaved": "text",
            "offset": 0,
            "scroll_offset": [0.0, 0.0],
            "confirmed": true,
        });
        info.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        serde_json::from_value::<lapce_app::editor::EditorInfo>(info).unwrap()
    };
    assert_eq!(info(json!({})).text_from, None);
    let stored = json!({ "text_from": { "bytes": "00ff" } });
    let stamp = lapce_rpc::disk::DiskStamp::Bytes("00ff".to_string());
    assert_eq!(info(stored).text_from, Some(stamp));
}

fn bytes_that_are_no_text_are_a_change_like_any_other() {
    let mut lapce = Lapce::start(two_files());
    open_confirmed(&mut lapce, "a.txt");
    type_unsaved(&mut lapce, "MINE ");
    let theirs = [b'x', 0xff, 0xfe];
    write_on_disk(&lapce, "a.txt", theirs);
    wait_marked(&mut lapce, "a.txt");
    save_and_answer(&mut lapce, "a.txt", "Use the disk's text");
    let said = messages(&lapce);
    assert!(
        said[0].contains("Can't read") && said[0].contains("UTF-8"),
        "{said:?}"
    );
    let editor = editors_on(&lapce, "a.txt").remove(0);
    assert_eq!(
        (editor.text.as_str(), editor.changed),
        ("MINE alpha\n", true)
    );
    let path = lapce.fixture.workspace().join("a.txt");
    assert_eq!(std::fs::read(&path).unwrap(), theirs);
    save_and_answer(&mut lapce, "a.txt", "Overwrite");
    wait_saved(&mut lapce, "a.txt", "MINE alpha\n");
}

fn a_deleted_file_back_with_other_text_is_marked_as_changed() {
    let mut lapce = Lapce::start(two_files());
    open_confirmed(&mut lapce, "a.txt");
    type_unsaved(&mut lapce, "MINE ");
    std::fs::remove_file(lapce.fixture.workspace().join("a.txt")).unwrap();
    wait_deleted(&mut lapce, "a.txt");
    write_on_disk(&lapce, "a.txt", "theirs\n");
    wait_marked(&mut lapce, "a.txt");
    assert!(!has_node(&lapce.snapshot(), &gone("a.txt")));
    save_and_answer(&mut lapce, "a.txt", "Cancel");
    std::fs::remove_file(lapce.fixture.workspace().join("a.txt")).unwrap();
    wait_deleted(&mut lapce, "a.txt");
    // There is nothing to write over.
    save(&mut lapce);
    wait_saved(&mut lapce, "a.txt", "MINE alpha\n");
    assert_nothing_asked(&mut lapce);
}

/// Unsaved text undone under the mark, then the file goes and comes back with other text.
fn an_undo_under_the_mark_can_be_redone_after_the_file_was_gone() {
    let mut lapce = unsaved_and_changed("theirs\n");
    lapce.focus_editor();
    lapce.press_command_key("z", &[]);
    lapce.settle();
    std::fs::remove_file(lapce.fixture.workspace().join("a.txt")).unwrap();
    wait_deleted(&mut lapce, "a.txt");
    write_on_disk(&lapce, "a.txt", "theirs again\n");
    wait_marked(&mut lapce, "a.txt");
    lapce.press_command_key("z", &["shift"]);
    lapce.settle();
    assert_eq!(active_editor_text(&lapce), "MINE alpha\n", "the redo");
}

/// Stands in for a full disk, in this process alone. It holds for root too.
#[cfg(unix)]
fn limit_file_size(size: Option<u64>) {
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: the limit outlives the calls. A write over it fails once the signal is ignored.
    unsafe {
        libc::signal(libc::SIGXFSZ, libc::SIG_IGN);
        assert_eq!(libc::getrlimit(libc::RLIMIT_FSIZE, &mut limit), 0);
        limit.rlim_cur = size.map_or(limit.rlim_max, |size| size as _);
        assert_eq!(libc::setrlimit(libc::RLIMIT_FSIZE, &limit), 0);
    }
}

#[cfg(unix)]
fn autosave_goes_on_after_an_overwrite_that_broke_off() {
    let mut lapce = Lapce::start(autosaving(two_files()));
    open_confirmed(&mut lapce, "a.txt");
    let long = "0123456789abcde\n".repeat(3 << 16);
    let mine = long.clone() + "alpha\n";
    with_first_tab(&mut lapce, move |tab| {
        use floem::reactive::SignalGet;
        use lapce_core::{
            cursor::CursorAffinity, editor::EditType, selection::Selection,
        };
        let editor = tab.main_split.active_editor.get_untracked().unwrap();
        let start = Selection::caret(0, CursorAffinity::Backward);
        editor
            .doc()
            .do_raw_edit(&[(start, long.as_str())], EditType::InsertChars);
    });
    write_on_disk(&lapce, "a.txt", "theirs\n");
    wait_marked(&mut lapce, "a.txt");
    save(&mut lapce);
    lapce.wait_for("the question", |o| asks(o, "a.txt"));
    limit_file_size(Some(1 << 20));
    give_answer(&mut lapce, "Overwrite");
    let said = messages(&lapce);
    limit_file_size(None);
    let copy = "a.txt.lapce-copy";
    assert!(
        said.iter()
            .any(|m| m.contains("Can't save") && m.contains(copy)),
        "{said:?}"
    );
    assert_eq!(on_disk(&lapce, copy).as_deref(), Some("theirs\n"));
    assert_eq!(on_disk(&lapce, "a.txt").unwrap().len(), 1 << 20);
    assert!(!has_node(&lapce.snapshot(), &changed("a.txt")), "marked");
    type_unsaved(&mut lapce, "x");
    pass_autosaves(&mut lapce);
    assert!(
        on_disk(&lapce, "a.txt") == Some(format!("x{mine}")),
        "saved"
    );
    assert_eq!(on_disk(&lapce, copy), None);
}

/// a.txt with a long unsaved text over "theirs\n", whose save has broken off, and the copy's name.
#[cfg(unix)]
fn a_broken_overwrite(lapce: &mut Lapce) -> &'static str {
    open_confirmed(lapce, "a.txt");
    let long = "0123456789abcde\n".repeat(3 << 16);
    with_first_tab(lapce, move |tab| {
        use floem::reactive::SignalGet;
        use lapce_core::{
            cursor::CursorAffinity, editor::EditType, selection::Selection,
        };
        let editor = tab.main_split.active_editor.get_untracked().unwrap();
        let start = Selection::caret(0, CursorAffinity::Backward);
        editor
            .doc()
            .do_raw_edit(&[(start, long.as_str())], EditType::InsertChars);
    });
    write_on_disk(lapce, "a.txt", "theirs\n");
    wait_marked(lapce, "a.txt");
    save(lapce);
    lapce.wait_for("the question", |o| asks(o, "a.txt"));
    limit_file_size(Some(1 << 20));
    give_answer(lapce, "Overwrite");
    limit_file_size(None);
    let copy = "a.txt.lapce-copy";
    assert_eq!(on_disk(lapce, copy).as_deref(), Some("theirs\n"));
    copy
}

fn is_listed(o: &str, name: &str) -> bool {
    has_node(o, &format!("TreeItem \"{name}\""))
}

/// Another program makes a file, so that the explorer reads its folder again.
fn a_reread(lapce: &mut Lapce, name: &str) {
    write_on_disk(lapce, name, "x\n");
    lapce.wait_for("the new file is listed", |o| is_listed(o, name));
}

#[cfg(unix)]
fn a_copy_that_stays_is_listed() {
    let mut lapce = Lapce::start(two_files());
    let copy = a_broken_overwrite(&mut lapce);
    lapce.wait_for_within(Duration::from_secs(5), "the copy is listed", |o| {
        is_listed(o, copy)
    });
}

#[cfg(unix)]
fn a_copy_that_a_save_removes_is_listed_no_more() {
    let mut lapce = Lapce::start(two_files());
    let copy = a_broken_overwrite(&mut lapce);
    a_reread(&mut lapce, "n1.txt");
    let outline = lapce.snapshot();
    assert!(is_listed(&outline, copy), "{outline}");
    save(&mut lapce);
    assert_eq!(on_disk(&lapce, copy), None);
    lapce.wait_for_within(
        Duration::from_secs(5),
        "the copy is gone from the list",
        |o| !is_listed(o, copy),
    );
}

#[cfg(unix)]
fn a_copy_that_the_person_removes_is_listed_no_more() {
    let mut lapce = Lapce::start(two_files());
    let copy = a_broken_overwrite(&mut lapce);
    a_reread(&mut lapce, "n1.txt");
    std::fs::remove_file(lapce.fixture.workspace().join(copy)).unwrap();
    lapce.wait_for_within(
        Duration::from_secs(5),
        "the copy is gone from the list",
        |o| !is_listed(o, copy),
    );
}

/// Opened to look at what was there, with a change of its own to it.
#[cfg(unix)]
fn a_copy_open_in_a_tab() {
    let mut lapce = Lapce::start(two_files());
    let copy = a_broken_overwrite(&mut lapce);
    let path = lapce.fixture.workspace().join(copy);
    open_path(&mut lapce, path.clone());
    lapce.wait_until_app("the copy is open", |l| editors_on(l, copy).len() == 1);
    assert_eq!(editors_on(&lapce, copy)[0].text, "theirs\n");
    std::fs::write(&path, "theirs, changed\n").unwrap();
    lapce.wait_until_app("the change shows", |l| {
        editors_on(l, copy)[0].text == "theirs, changed\n"
    });
    type_unsaved(&mut lapce, "x");
    save_unasked(&mut lapce, copy);
    assert_eq!(on_disk(&lapce, copy).as_deref(), Some("xtheirs, changed\n"));
    std::fs::remove_file(&path).unwrap();
    lapce.wait_for_within(Duration::from_secs(5), "seen as deleted", |o| {
        has_node(o, &gone(copy)) || !has_node(o, &format!("Label value=\"{copy}\""))
    });
}

/// a.txt with "MINE " typed and a formatter that is up, which puts an "f" before the text.
pub fn unsaved_with_a_formatter(settings: &str) -> Lapce {
    let settings = format!("[editor]\nformat-on-save = true\n{settings}");
    let fixture = two_files().settings(&settings);
    let fixture = fixture.language_server(crate::language_server::Script::new());
    let mut lapce = Lapce::start(fixture);
    open_confirmed(&mut lapce, "a.txt");
    let started = std::time::Instant::now();
    while !active_editor_text(&lapce).starts_with('f') {
        assert!(started.elapsed() < Duration::from_secs(30), "no formatter");
        type_unsaved(&mut lapce, "x");
        save(&mut lapce);
    }
    type_unsaved(&mut lapce, "MINE ");
    lapce
}

/// The change comes right before the save, so Lapce has not heard of it.
fn cancelling_a_save_that_formats_leaves_the_text_unformatted() {
    let mut lapce = unsaved_with_a_formatter("");
    let mine = active_editor_text(&lapce);
    write_on_disk(&lapce, "a.txt", "theirs\n");
    lapce.press_command_key("s", &[]);
    lapce.wait_for("the question", |o| asks(o, "a.txt"));
    give_answer(&mut lapce, "Cancel");
    assert_eq!(active_editor_text(&lapce), mine);
    save_and_answer(&mut lapce, "a.txt", "Overwrite");
    wait_saved(&mut lapce, "a.txt", &format!("f{mine}"));
}

fn an_autosave_that_is_refused_leaves_the_text_unformatted() {
    let mut lapce = unsaved_with_a_formatter("autosave-interval = 100\n");
    let mine = active_editor_text(&lapce);
    write_on_disk(&lapce, "a.txt", "theirs\n");
    pass_autosaves(&mut lapce);
    wait_marked(&mut lapce, "a.txt");
    assert_eq!(active_editor_text(&lapce), mine);
    assert_eq!(on_disk(&lapce, "a.txt").as_deref(), Some("theirs\n"));
}

/// Each label of the node, as its value and its place: x, y, width and height.
fn labels_in(outline: &str, node: &str) -> Vec<(String, (f64, f64, f64, f64))> {
    let indent = |line: &str| line.len() - line.trim_start().len();
    let mut lines = outline
        .lines()
        .skip_while(|line| !line.trim_start().starts_with(node));
    let depth = indent(lines.next().expect("the node"));
    lines
        .take_while(|line| indent(line) > depth)
        .filter(|line| line.trim_start().starts_with("Label value="))
        .map(|line| {
            let value = line.split('"').nth(1).unwrap().to_string();
            (value, bounds(line).unwrap())
        })
        .collect()
}

/// The name has no space at which it could be broken.
fn a_question_wraps_its_text_and_a_long_name() {
    let name = format!("{}.txt", "a_long_name".repeat(8));
    let mut lapce = Lapce::start(Fixture::new().file(&name, "alpha\n"));
    let path = lapce.fixture.workspace().join(&name);
    open_path(&mut lapce, path);
    type_unsaved(&mut lapce, "MINE ");
    write_on_disk(&lapce, &name, "theirs\n");
    wait_marked(&mut lapce, &name);
    save(&mut lapce);
    lapce.wait_for("the question", |o| asks(o, &name));
    let outline = lapce.snapshot();
    let question = find_node(&outline, "AlertDialog").and_then(bounds);
    let (x, y, width, height) = question.unwrap();
    let labels = labels_in(&outline, "AlertDialog");
    let button = labels.iter().find(|(text, _)| text == "Cancel").unwrap();
    let line = button.1.3;
    // The title would have two lines if it were broken at its spaces alone.
    for ((text, place), lines) in labels.iter().zip([3.5, 1.5]) {
        assert!(place.3 > lines * line, "too few lines in {place:?}: {text}");
    }
    for (text, place) in &labels {
        let is_in = place.0 >= x
            && place.1 >= y
            && place.0 + place.2 <= x + width
            && place.1 + place.3 <= y + height;
        assert!(is_in, "{place:?} is out of {question:?}: {text}");
    }
    for pair in labels.windows(2) {
        let (above, below) = (pair[0].1, pair[1].1);
        assert!(above.1 + above.3 <= below.1, "{pair:?}");
    }
}

fn a_message_wraps_a_long_path() {
    let path = format!("/{}/a.txt", "a_long_folder".repeat(12));
    let mut lapce = Lapce::start(two_files());
    let message = format!("Can't save {path}");
    let told = message.clone();
    with_first_tab(&mut lapce, move |tab| {
        tab.common.show_error("Save", told);
    });
    lapce.settle();
    let outline = lapce.snapshot();
    let title = find_node(&outline, "Label value=\"Save\"").and_then(bounds);
    let text = find_node(&outline, &format!("Label value=\"{message}\""));
    let ((_, _, _, line), (x, _, width, height)) =
        (title.unwrap(), text.and_then(bounds).unwrap());
    // It would have three lines if it were broken at its spaces and slashes alone.
    assert!(height > 4.0 * line, "too few lines in {height}");
    assert!(x + width <= 800.0, "{x} and {width} in a window of 800");
}

fn a_file_that_was_not_there_and_was_made_since_is_asked_about() {
    let mut lapce = Lapce::start(two_files());
    let new = lapce.fixture.workspace().join("new.txt");
    open_path(&mut lapce, new);
    type_unsaved(&mut lapce, "MINE");
    write_on_disk(&lapce, "new.txt", "theirs\n");
    save_and_answer(&mut lapce, "new.txt", "Cancel");
    assert_eq!(on_disk(&lapce, "new.txt").as_deref(), Some("theirs\n"));
    save_and_answer(&mut lapce, "new.txt", "Overwrite");
    wait_saved(&mut lapce, "new.txt", "MINE");
}

fn a_renamed_file_keeps_its_mark_and_is_asked_about() {
    let mut lapce = unsaved_and_changed("theirs\n");
    rename(&mut lapce, "a.txt", "z.txt");
    wait_marked(&mut lapce, "z.txt");
    let fixture = lapce.fixture.clone();
    drop(lapce);
    let mut lapce = Lapce::start(fixture);
    lapce.settle();
    assert!(
        has_node(&lapce.snapshot(), &changed("z.txt")),
        "after a restart"
    );
    save_and_answer(&mut lapce, "z.txt", "Overwrite");
    wait_saved(&mut lapce, "z.txt", "MINE alpha\n");
}

/// Each window has a proxy of its own, as a tab of the same window has.
fn two_windows_on_one_folder_ask_about_each_others_saves() {
    let mut lapce = Lapce::start(two_files());
    open_confirmed(&mut lapce, "a.txt");
    type_unsaved(&mut lapce, "FIRST ");
    let workspace = lapce.fixture.workspace().to_path_buf();
    lapce.with_app(move |app| {
        use floem::reactive::SignalGet;
        use lapce_app::{command::WindowCommand, workspace::LapceWorkspace};
        let windows = app.windows.get_untracked();
        let window = windows.values().next().unwrap();
        let workspace = LapceWorkspace {
            path: Some(workspace),
            ..Default::default()
        };
        let command = WindowCommand::NewWorkspaceTab {
            workspace,
            end: true,
        };
        window.common.window_command.send(command);
    });
    lapce.settle();
    let in_second = |lapce: &mut Lapce, text: &'static str| {
        let a = lapce.fixture.workspace().join("a.txt");
        lapce.with_app(move |app| {
            use floem::reactive::SignalGet;
            use lapce_core::{
                cursor::CursorAffinity, editor::EditType, selection::Selection,
            };
            let tab = app.active_window_tab().unwrap();
            let (doc, _) = tab.main_split.get_doc(a, None);
            if !text.is_empty() {
                assert!(doc.loaded.get_untracked());
                let start = Selection::caret(0, CursorAffinity::Backward);
                doc.do_raw_edit(&[(start, text)], EditType::InsertChars);
                save_doc(&doc);
            }
        });
        lapce.settle();
    };
    in_second(&mut lapce, "");
    in_second(&mut lapce, "SECOND ");
    let path = lapce.fixture.workspace().join("a.txt");
    lapce.wait_until("the second saves unasked", || {
        std::fs::read_to_string(&path).is_ok_and(|text| text == "SECOND alpha\n")
    });
    lapce.run_command("Go To Previous Window Tab");
    lapce.settle();
    save_and_answer(&mut lapce, "a.txt", "Overwrite");
    wait_saved(&mut lapce, "a.txt", "FIRST alpha\n");
    lapce.run_command("Go To Next Window Tab");
    // Its own text was saved, so it takes the first one's.
    let a = path.clone();
    lapce.wait_until_app(
        "the second has taken the first one's text",
        move |lapce| {
            let a = a.clone();
            lapce.with_app(move |app| {
                use floem::reactive::SignalWith;
                let docs = app.active_window_tab().unwrap().main_split.docs;
                docs.with_untracked(|docs| {
                    let text = docs[&a].buffer.with_untracked(|b| b.to_string());
                    text == "FIRST alpha\n"
                })
            })
        },
    );
    in_second(&mut lapce, "THIRD ");
    lapce.wait_until("the second saves over what it has taken", || {
        std::fs::read_to_string(&path)
            .is_ok_and(|text| text == "THIRD FIRST alpha\n")
    });
}

/// A question that comes without cause teaches people to press "Overwrite".
fn save_after_save_asks_nothing(
    text: &str,
    settings: &str,
    autosave: bool,
) -> Lapce {
    let fixture = two_files().file("m.txt", text).settings(settings);
    let fixture = fixture.language_server(crate::language_server::Script::new());
    let mut lapce = Lapce::start(fixture);
    open_confirmed(&mut lapce, "m.txt");
    lapce.focus_editor();
    for n in 0..50 {
        match n % 5 {
            // Back to the saved text, and on again.
            3 => {
                type_unsaved(&mut lapce, "u");
                lapce.press_command_key("z", &[]);
                lapce.settle();
                save_unasked(&mut lapce, "m.txt");
                type_unsaved(&mut lapce, "v");
            }
            4 => {
                lapce.press_key("Enter", &[]);
                lapce.type_text("w");
            }
            _ => type_unsaved(&mut lapce, "t"),
        }
        if autosave && n % 2 == 0 {
            pass_autosaves(&mut lapce);
        }
        lapce.press_command_key("s", &[]);
        lapce.settle();
        if n % 10 == 0 {
            // Long enough for the reports of its own saves.
            lapce.never(Duration::from_millis(300), "", || false);
        }
        let outline = lapce.snapshot();
        assert!(
            !has_node(&outline, "AlertDialog"),
            "save {n} asks; {outline}"
        );
        assert!(
            !has_node(&outline, &changed("m.txt")),
            "save {n}: {outline}"
        );
        assert!(!editors_on(&lapce, "m.txt")[0].changed, "save {n} is done");
    }
    let said = messages(&lapce);
    assert!(!said.iter().any(|m| m.contains("save")), "{said:?}");
    lapce
}

const MIXED: &str = "one\r\ntwo\nthree\r\nfour\r\n";

fn fifty_saves_ask_nothing() {
    save_after_save_asks_nothing("one\ntwo\n", "", false);
}

fn fifty_saves_of_mixed_line_endings_ask_nothing() {
    let settings = "[editor]\nnormalize-line-endings = false\n";
    let lapce = save_after_save_asks_nothing(MIXED, settings, false);
    let text = on_disk(&lapce, "m.txt").unwrap();
    assert!(
        text.contains("one\r\ntwo\nthree\r\n"),
        "still mixed: {text:?}"
    );
    assert_eq!(text, active_editor_text(&lapce));
}

/// The app shows a lone carriage return as a line ending, and the disk keeps it.
fn saves_of_a_file_with_a_lone_carriage_return_ask_nothing() {
    let mut lapce = Lapce::start(two_files().file("m.txt", "one\rtwo\nthree\n"));
    open_confirmed(&mut lapce, "m.txt");
    for text in ["1", "2", "3"] {
        type_unsaved(&mut lapce, text);
        save(&mut lapce);
        lapce.never(Duration::from_millis(300), "", || false);
        assert_nothing_asked(&mut lapce);
        assert!(!has_node(&lapce.snapshot(), &changed("m.txt")));
        assert!(!editors_on(&lapce, "m.txt")[0].changed);
    }
    let text = on_disk(&lapce, "m.txt").unwrap();
    assert!(text.starts_with("321one"), "{text:?}");
}

fn fifty_saves_with_autosave_and_format_on_save_ask_nothing() {
    let settings = "[editor]\nautosave-interval = 100\nformat-on-save = true\n";
    let lapce = save_after_save_asks_nothing(MIXED, settings, true);
    let text = on_disk(&lapce, "m.txt").unwrap();
    assert!(text.starts_with('f'), "formatted: {text:?}");
    assert_eq!(text, active_editor_text(&lapce));
}

/// Lets the time of several autosaves pass on the headless clock.
pub fn pass_autosaves(lapce: &mut Lapce) {
    for _ in 0..3 {
        lapce.with_headless(|lapce| {
            lapce.app.advance_clock(Duration::from_millis(150))
        });
        lapce.settle();
    }
}

fn autosaving(fixture: Fixture) -> Fixture {
    fixture.settings("[editor]\nautosave-interval = 100\n")
}

fn autosave_does_not_write_a_deleted_file_again() {
    // The first run has no autosave, so the text is still unsaved when the file goes.
    let fixture = Fixture::new().file("a.txt", "alpha\n");
    let mut lapce = Lapce::start(fixture.clone());
    open_confirmed(&mut lapce, "a.txt");
    type_unsaved(&mut lapce, "NEW ");
    let path = fixture.workspace().join("a.txt");
    std::fs::remove_file(&path).unwrap();
    wait_deleted(&mut lapce, "a.txt");
    drop(lapce);

    let mut lapce = Lapce::start(autosaving(fixture));
    lapce.wait_for("a.txt's mark", |o| has_node(o, &gone("a.txt")));
    let restored = editors_on(&lapce, "a.txt");
    assert_eq!(restored[0].text, "NEW alpha\n");
    assert_eq!(restored[0].caret, 4, "the caret after the restart");
    pass_autosaves(&mut lapce);
    assert!(!path.exists(), "a.txt written after a restart");
    type_unsaved(&mut lapce, "x");
    pass_autosaves(&mut lapce);
    assert!(!path.exists(), "a.txt written after a letter");
    // A save ends it.
    save(&mut lapce);
    wait_saved(&mut lapce, "a.txt", "xNEW alpha\n");
    type_unsaved(&mut lapce, "y");
    pass_autosaves(&mut lapce);
    wait_saved(&mut lapce, "a.txt", "yxNEW alpha\n");
}

fn an_autosave_due_as_the_file_is_deleted_does_not_write_it() {
    let mut lapce =
        Lapce::start(autosaving(Fixture::new().file("a.txt", "alpha\n")));
    open_confirmed(&mut lapce, "a.txt");
    let path = lapce.fixture.workspace().join("a.txt");
    type_unsaved(&mut lapce, "NEW ");
    // The autosave comes before the report of the deletion can.
    std::fs::remove_file(&path).unwrap();
    pass_autosaves(&mut lapce);
    wait_deleted(&mut lapce, "a.txt");
    pass_autosaves(&mut lapce);
    assert!(!path.exists(), "a.txt written again");
    assert!(has_node(&lapce.snapshot(), &gone("a.txt")));
    let messages = messages(&lapce);
    assert!(messages.is_empty(), "no message: {messages:?}");
}

/// The middle of each of the terminal panel's buttons called `name`, from left to right.
pub fn terminal_buttons(lapce: &mut Lapce, name: &str) -> Vec<(f64, f64)> {
    let outline = lapce.snapshot();
    let plus = find_node(&outline, "Button \"New Terminal\"").and_then(bounds);
    let (_, top, _, height) = plus.expect("the terminal panel's +");
    let mut middles: Vec<_> = nodes(&outline)
        .filter(|node| node.starts_with(&format!("Button {name:?}")))
        .filter_map(bounds)
        .map(|(x, y, w, h)| (x + w / 2.0, y + h / 2.0))
        .filter(|(_, y)| (top..top + height).contains(y))
        .collect();
    middles.sort_by(|a, b| a.0.total_cmp(&b.0));
    middles
}

fn is_terminal_maximized(lapce: &Lapce) -> bool {
    read_first_tab(lapce, |tab| tab.panel.panel_bottom_maximized(false))
}

/// The + moves aside for the new tab, which the second click is on.
fn two_quick_clicks_on_the_terminals_plus_leave_the_panels_size() {
    let mut lapce = Lapce::start(two_files());
    let open = terminals(&lapce).0.len();
    let (x, y) = terminal_buttons(&mut lapce, "New Terminal")[0];
    lapce.click_at(x, y);
    lapce.click_at(x, y);
    lapce.settle();
    assert_eq!(terminals(&lapce).0.len(), open + 1);
    assert!(!is_terminal_maximized(&lapce));
}

/// Two quick clicks where the X of tab `tab` of two is, and how many tabs are left.
fn click_twice_on_the_x_of_a_terminal(tab: usize) -> usize {
    let mut lapce = Lapce::start(two_files());
    while terminals(&lapce).0.len() < 2 {
        let (x, y) = terminal_buttons(&mut lapce, "New Terminal")[0];
        pass_time(&mut lapce, 1000);
        lapce.click_at(x, y);
        lapce.settle();
    }
    let (x, y) = terminal_buttons(&mut lapce, "Close")[tab];
    pass_time(&mut lapce, 1000);
    lapce.click_at(x, y);
    lapce.click_at(x, y);
    lapce.settle();
    assert!(!is_terminal_maximized(&lapce));
    terminals(&lapce).0.len()
}

/// The second click is on the X of the tab that has moved up.
fn two_quick_clicks_on_a_terminal_tabs_x_leave_the_panels_size() {
    assert_eq!(click_twice_on_the_x_of_a_terminal(0), 0);
}

/// The second click is beside the tabs.
fn two_quick_clicks_on_the_last_terminal_tabs_x_leave_the_panels_size() {
    assert_eq!(click_twice_on_the_x_of_a_terminal(1), 1);
}

fn a_double_click_on_a_terminals_title_maximizes_after_a_click_on_the_plus() {
    let mut lapce = Lapce::start(two_files());
    let (x, y) = terminal_buttons(&mut lapce, "New Terminal")[0];
    lapce.click_at(x, y);
    lapce.settle();
    pass_time(&mut lapce, 1000);
    let (x, y) = terminal_buttons(&mut lapce, "Close")[0];
    lapce.click_at(x - 60.0, y);
    lapce.click_at(x - 60.0, y);
    lapce.settle();
    assert!(is_terminal_maximized(&lapce));
}

/// The first press is on the title, a pixel beside the X: two that are further apart are no
/// double click.
fn a_second_quick_click_on_a_terminal_tabs_x_leaves_the_panels_size() {
    let mut lapce = Lapce::start(two_files());
    let (x, y) = terminal_buttons(&mut lapce, "New Terminal")[0];
    lapce.click_at(x, y);
    lapce.settle();
    pass_time(&mut lapce, 1000);
    let (middle, y) = terminal_buttons(&mut lapce, "Close")[1];
    let outline = lapce.snapshot();
    let (_, _, width, _) = bounds(&node_line(&outline, "Button \"Close\"")).unwrap();
    let edge = middle - width / 2.0;
    lapce.click_at(edge - 1.0, y);
    lapce.click_at(edge + 1.0, y);
    lapce.settle();
    assert_eq!(terminals(&lapce).0.len(), 1);
    assert!(!is_terminal_maximized(&lapce));
}

fn a_double_click_on_the_terminals_header_maximizes_the_panel() {
    let mut lapce = Lapce::start(two_files());
    let (x, _) = terminal_buttons(&mut lapce, "Close")[0];
    // On the tab's title, then beside the tab.
    for (x, maximized) in [(x - 60.0, true), (x + 100.0, false)] {
        let (_, y) = terminal_buttons(&mut lapce, "Close")[0];
        lapce.click_at(x, y);
        lapce.click_at(x, y);
        lapce.settle();
        assert_eq!(is_terminal_maximized(&lapce), maximized, "at {x}");
        pass_time(&mut lapce, 1000);
    }
}

/// Shows `texts` as messages, in order.
fn show_messages(lapce: &mut Lapce, texts: &'static [&'static str]) {
    with_first_tab(lapce, move |tab| {
        for text in texts {
            tab.common.show_error("Said", text.to_string());
        }
    });
    lapce.settle();
}

/// The middle of the X of the first message.
fn first_messages_x(lapce: &mut Lapce) -> (f64, f64) {
    let outline = lapce.snapshot();
    let title = find_node(&outline, "Label value=\"Said\"").and_then(bounds);
    let (left, top, _, height) = title.expect("a message");
    let x = nodes(&outline)
        .filter(|node| node.trim_start().starts_with("Button \"Close\""))
        .filter_map(bounds)
        .find(|(x, y, _, _)| *x > left && (*y - top).abs() < height)
        .unwrap_or_else(|| panic!("no X in\n{outline}"));
    (x.0 + x.2 / 2.0, x.1 + x.3 / 2.0)
}

fn two_quick_clicks_on_the_x_close_two_messages() {
    let mut lapce = Lapce::start(two_files());
    show_messages(&mut lapce, &["one", "two"]);
    let (x, y) = first_messages_x(&mut lapce);
    lapce.click_at(x, y);
    lapce.click_at(x, y);
    lapce.settle();
    assert!(messages(&lapce).is_empty(), "{:?}", messages(&lapce));
}

fn two_quick_clicks_on_the_x_leave_the_third_message() {
    let mut lapce = Lapce::start(two_files());
    show_messages(&mut lapce, &["one", "two", "three"]);
    let (x, y) = first_messages_x(&mut lapce);
    lapce.click_at(x, y);
    lapce.click_at(x, y);
    lapce.settle();
    assert_eq!(messages(&lapce), ["three"]);
}

fn a_message_that_comes_between_two_clicks_stays() {
    let mut lapce = Lapce::start(two_files());
    show_messages(&mut lapce, &["one", "two"]);
    let (x, y) = first_messages_x(&mut lapce);
    lapce.click_at(x, y);
    show_messages(&mut lapce, &["three"]);
    lapce.click_at(x, y);
    lapce.settle();
    assert_eq!(messages(&lapce), ["three"]);
}

fn a_double_click_on_a_messages_text_closes_that_one() {
    let mut lapce = Lapce::start(two_files());
    show_messages(&mut lapce, &["one", "two", "three"]);
    let outline = lapce.snapshot();
    let text = find_node(&outline, "Label value=\"two\"").and_then(bounds);
    let (x, y, width, height) = text.expect("the text");
    let middle = (x + width / 2.0, y + height / 2.0);
    lapce.click_at(middle.0, middle.1);
    assert_eq!(messages(&lapce), ["one", "two", "three"], "after one click");
    lapce.click_at(middle.0, middle.1);
    lapce.settle();
    assert_eq!(messages(&lapce), ["one", "three"]);
}

pub fn messages(lapce: &Lapce) -> Vec<String> {
    read_first_tab(lapce, |tab| {
        use floem::reactive::SignalGet;
        let messages = tab.messages.get_untracked();
        messages.into_iter().map(|m| m.message.message).collect()
    })
}

fn a_deleted_file_that_comes_back_loses_its_mark() {
    let mut lapce = Lapce::start(two_files());
    open_confirmed(&mut lapce, "b.txt");
    open_confirmed(&mut lapce, "a.txt");
    let workspace = lapce.fixture.workspace().to_path_buf();
    let (a, away) = (workspace.join("a.txt"), workspace.join("away"));
    let back = |lapce: &mut Lapce, what: &str| {
        lapce.wait_for(what, |o| !has_node(o, &gone("a.txt")));
        lapce.settle();
        let editors = editors_on(lapce, "a.txt");
        (editors[0].text.clone(), editors[0].changed)
    };

    std::fs::remove_file(&a).unwrap();
    wait_deleted(&mut lapce, "a.txt");
    std::fs::write(&a, "theirs\n").unwrap();
    let written = back(&mut lapce, "written anew");
    assert_eq!(written, ("theirs\n".to_string(), false));

    // With the time it had, which is all the proxy compares for a file that never went.
    std::fs::rename(&a, &away).unwrap();
    wait_deleted(&mut lapce, "a.txt");
    std::fs::rename(&away, &a).unwrap();
    let moved = back(&mut lapce, "moved back");
    assert_eq!(moved, ("theirs\n".to_string(), false));

    type_unsaved(&mut lapce, "MINE ");
    std::fs::rename(&a, &away).unwrap();
    wait_deleted(&mut lapce, "a.txt");
    std::fs::rename(&away, &a).unwrap();
    let moved = back(&mut lapce, "moved back with unsaved text");
    assert!(moved.1 && moved.0.contains("MINE "), "{moved:?}");

    std::fs::remove_file(&a).unwrap();
    wait_deleted(&mut lapce, "a.txt");
    std::fs::write(&a, "again\n").unwrap();
    let written = back(&mut lapce, "written anew with unsaved text");
    assert!(written.1 && written.0.contains("MINE "), "{written:?}");
}

fn a_file_never_on_disk_is_not_marked_and_autosave_writes_it() {
    let fixture = two_files();
    let new = fixture.workspace().join("new.txt");
    let mut lapce = Lapce::start(fixture.clone());
    open_path(&mut lapce, new.clone());
    type_unsaved(&mut lapce, "NEW");
    open_confirmed(&mut lapce, "a.txt");
    type_unsaved(&mut lapce, "MINE ");
    assert!(!new.exists());
    drop(lapce);
    std::fs::remove_file(fixture.workspace().join("a.txt")).unwrap();

    let mut lapce = Lapce::start(autosaving(fixture));
    lapce.wait_for("a.txt, deleted between the runs, is marked", |o| {
        has_node(o, &gone("a.txt"))
    });
    pass_autosaves(&mut lapce);
    lapce.wait_until("new.txt is written", || {
        std::fs::read_to_string(&new).is_ok_and(|text| text == "NEW")
    });
    let outline = lapce.snapshot();
    assert!(!has_node(&outline, &gone("new.txt")), "{outline}");
    assert_eq!(on_disk(&lapce, "a.txt"), None, "a.txt is not written");
}

fn a_file_lapce_deleted_keeps_only_the_tabs_with_unsaved_text() {
    let fixture = two_files()
        .file("dir/c.txt", "c\n")
        .file("dir/d.txt", "d\n");
    let mut lapce = Lapce::start(fixture);
    let workspace = lapce.fixture.workspace().to_path_buf();
    open_confirmed(&mut lapce, "a.txt");
    open_confirmed(&mut lapce, "b.txt");
    type_unsaved(&mut lapce, "NEW ");
    open_path(&mut lapce, workspace.join("dir/c.txt"));
    open_path(&mut lapce, workspace.join("dir/d.txt"));
    type_unsaved(&mut lapce, "NEW ");
    // What the trash's answer sends, without a file in the user's own trash.
    let deleted = [workspace.join("a.txt"), workspace.join("b.txt")];
    for path in &deleted {
        std::fs::remove_file(path).unwrap();
    }
    std::fs::remove_dir_all(workspace.join("dir")).unwrap();
    with_first_tab(&mut lapce, move |tab| {
        use lapce_app::command::InternalCommand;
        for path in deleted.into_iter().chain([workspace.join("dir")]) {
            tab.common
                .internal_command
                .send(InternalCommand::PathDeleted { path });
        }
    });
    lapce.wait_for("the marks of what stays", |o| {
        has_node(o, &gone("b.txt")) && has_node(o, &gone("d.txt"))
    });
    assert_nothing_asked(&mut lapce);
    let open = ["a.txt", "b.txt", "c.txt", "d.txt"]
        .map(|name| editors_on(&lapce, name).len());
    assert_eq!(open, [0, 1, 0, 1]);
}

/// On macOS the trash is the Finder's, which a test must not ask.
#[cfg(target_os = "linux")]
fn a_file_that_cannot_go_to_the_trash_keeps_its_tab_and_says_so() {
    let mut lapce = Lapce::start(two_files());
    open_confirmed(&mut lapce, "a.txt");
    let missing = lapce.fixture.workspace().join("missing.txt");
    with_first_tab(&mut lapce, move |tab| tab.common.trash(missing));
    lapce.wait_for("a message", |o| o.contains("missing.txt"));
    assert_eq!(editors_on(&lapce, "a.txt").len(), 1);
}

fn a_diff_tab_of_a_deleted_file_stays() {
    let mut lapce = Lapce::start(repository(true));
    open_a_diff_editor(&mut lapce);
    let path = lapce.fixture.workspace().join("changed.txt");
    std::fs::remove_file(&path).unwrap();
    let marked = "changed.txt (deleted)";
    let outline = lapce.wait_for("the diff tab's mark", |o| o.contains(marked));
    assert!(outline.contains("(Diff)"), "{outline}");
    let fixture = lapce.fixture.clone();
    drop(lapce);
    let mut lapce = Lapce::start(fixture);
    lapce.settle();
    let outline = lapce.snapshot();
    assert!(outline.contains("(Diff)"), "the diff tab again; {outline}");
}

fn the_palettes_preview_of_a_deleted_file_goes_on() {
    let mut lapce = Lapce::start(two_files());
    open_confirmed(&mut lapce, "b.txt");
    lapce.press_command_key("p", &[]);
    lapce.settle();
    lapce.type_keys("a.txt");
    lapce.settle();
    let shown = count_nodes(&lapce.snapshot(), "Label value=\"a.txt\"");
    std::fs::remove_file(lapce.fixture.workspace().join("a.txt")).unwrap();
    lapce.wait_for("the explorer without a.txt", |o| {
        count_nodes(o, "Label value=\"a.txt\"") < shown
    });
    lapce.press_key("Escape", &[]);
    lapce.settle();
    assert_eq!(editors_on(&lapce, "b.txt").len(), 1);
    let fixture = lapce.fixture.clone();
    drop(lapce);
    let lapce = Lapce::start(fixture);
    assert_eq!(editors_on(&lapce, "b.txt").len(), 1);
}

fn uninstall_leaves_a_theme_plugin_outside_the_plugins_folder() {
    let about = "name = \"own\"\nversion = \"0.1.0\"\nauthor = \"test\"\n\
                 display-name = \"Own Theme\"\ndescription = \"\"\n";
    let fixture = Fixture::new().file("own/volt.toml", about);
    let folder = fixture.workspace().join("own");
    let installed = fixture.profile().join("data").join("plugins").join("own");
    std::fs::create_dir_all(&installed).unwrap();
    std::fs::write(installed.join("volt.toml"), about).unwrap();
    let mut lapce = Lapce::start(fixture);
    let uninstall = |lapce: &mut Lapce, folder: &std::path::Path| {
        let volt = lapce_proxy::plugin::wasi::load_volt(folder).unwrap();
        with_first_tab(lapce, move |tab| tab.plugin.uninstall_volt(volt));
    };
    uninstall(&mut lapce, &folder);
    lapce.wait_for("the message", |o| {
        o.contains("Could not uninstall Own Theme: Lapce did not install it")
    });
    assert!(folder.join("volt.toml").exists());
    uninstall(&mut lapce, &installed);
    lapce.wait_until("the installed one is gone", || !installed.exists());
}

fn a_theme_whose_uninstall_fails_during_its_update_can_be_updated_again() {
    use floem::reactive::{SignalGet, SignalUpdate, SignalWith};
    let about = "name = \"own\"\nversion = \"0.1.0\"\nauthor = \"test\"\n\
                 display-name = \"Own Theme\"\ndescription = \"\"\n";
    let fixture = Fixture::new().file("own/volt.toml", about);
    let folder = fixture.workspace().join("own");
    let mut lapce = Lapce::start(fixture);
    let volt = lapce_proxy::plugin::wasi::load_volt(&folder).unwrap();
    let id = volt.id();
    with_first_tab(&mut lapce, move |tab| {
        let plugin = &tab.plugin;
        let info = volt.info();
        let listed = lapce_app::plugin::AvailableVoltData {
            info: tab.common.scope.create_rw_signal(info.clone()),
            icon: tab.common.scope.create_rw_signal(None),
            installing: tab.common.scope.create_rw_signal(false),
        };
        plugin.all.update(|all| {
            all.insert(info.id(), listed);
        });
        plugin.install_volt(info);
        plugin.uninstall_volt(volt);
    });
    lapce.wait_for("the message", |o| {
        o.contains("Could not uninstall Own Theme")
    });
    lapce.settle();
    let is_installing = read_first_tab(&lapce, move |tab| {
        tab.plugin
            .all
            .with_untracked(|all| all[&id].installing.get_untracked())
    });
    assert!(!is_installing);
    assert!(lapce.snapshot().contains("it was being uninstalled"));
}

/// Two files, and a plugin named Volt that is of this text and starts at once.
fn two_files_and_plugin(wat: &str) -> Fixture {
    let about = "name = \"volt\"\nversion = \"0.1.0\"\nauthor = \"test\"\n\
                 display-name = \"Volt\"\ndescription = \"\"\nwasm = \"volt.wat\"\n\
                 [activation]\nworkspace-contains = [\"**/*.txt\"]\n";
    let files = [
        ("volt.toml", about.as_bytes()),
        ("volt.wat", wat.as_bytes()),
    ];
    two_files().with_plugins().plugin("test.volt", &files)
}

fn a_plugin_off_for_a_workspace_starts_when_it_is_on_and_can_be_uninstalled() {
    let started = serde_json::json!({
        "jsonrpc": "2.0",
        "method": "window/showMessage",
        "params": { "type": 3, "message": "started" },
    });
    let wat = crate::language_server::plugin_text(&started.to_string());
    let mut lapce = Lapce::start(two_files_and_plugin(&wat));
    let starts = |lapce: &mut Lapce, times: usize| {
        lapce.wait_for("the plugin's start", |o| {
            o.matches("value=\"started\"").count() == times
        });
    };
    starts(&mut lapce, 1);
    let volt = read_first_tab(&lapce, |tab| {
        use floem::reactive::SignalGet;
        let installed = tab.plugin.installed.get_untracked();
        installed.values().next().unwrap().meta.get_untracked()
    });
    let folder = volt.dir.clone().unwrap();
    let info = volt.info();
    with_first_tab(&mut lapce, move |tab| {
        tab.plugin.disable_volt_for_ws(info.clone());
        tab.plugin.enable_volt_for_ws(info);
    });
    starts(&mut lapce, 2);
    with_first_tab(&mut lapce, move |tab| {
        tab.plugin.disable_volt_for_ws(volt.info());
        tab.plugin.uninstall_volt(volt);
    });
    lapce.wait_until("its folder is gone", || !folder.exists());
    lapce.settle();
    let left = read_first_tab(&lapce, |tab| {
        use floem::reactive::SignalGet;
        let plugin = &tab.plugin;
        let off = plugin.workspace_disabled.get_untracked();
        (plugin.installed.get_untracked().len(), off.len())
    });
    assert_eq!(left, (0, 0));
    starts(&mut lapce, 2);
}

/// What a plugin of this text has told in all once Lapce has started.
fn told_of_plugin(wat: &str) -> Vec<String> {
    let mut lapce = Lapce::start(two_files_and_plugin(wat));
    lapce.wait_for("the message", |o| o.contains("Plugin: Volt"));
    std::thread::sleep(std::time::Duration::from_millis(500));
    lapce.settle();
    let mut told = messages(&lapce);
    // The list of plugins cannot be fetched either, as a test runs offline.
    told.retain(|text| text.starts_with("Volt"));
    told
}

fn a_plugin_that_stops_is_told_once() {
    let wat = r#"(module
      (import "wasi_snapshot_preview1" "proc_exit" (func $exit (param i32)))
      (memory (export "memory") 1)
      (func (export "handle_rpc") (call $exit (i32.const 1))))"#;
    let told =
        "Volt has stopped: it exited with code 1. Reload Plugin starts it again.";
    assert_eq!(told_of_plugin(wat), [told]);
}

fn a_plugin_that_does_not_start_is_told_once() {
    let told = told_of_plugin("(module (memory (export \"memory\") 1))");
    assert!(told[0].starts_with("Volt did not start: "), "{told:?}");
    assert_eq!(told.len(), 1, "{told:?}");
}

fn a_plugin_that_cannot_be_downloaded_is_told_and_can_be_installed_again() {
    use floem::reactive::{RwSignal, SignalGet, SignalUpdate};
    let mut lapce = Lapce::start(two_files().file(
        "own/volt.toml",
        "name = \"volt\"\nversion = \"0.1.0\"\nauthor = \"test\"\n\
         display-name = \"Volt\"\ndescription = \"\"\n",
    ));
    // A theme is downloaded by Lapce itself, any other by the proxy.
    for wasm in [true, false] {
        let info = lapce_rpc::plugin::VoltInfo {
            name: "volt".to_string(),
            version: "0.1.0".to_string(),
            display_name: format!("Volt {wasm}"),
            author: "test".to_string(),
            description: String::new(),
            repository: None,
            wasm,
            updated_at_ts: 0,
        };
        let id = info.id();
        let told = format!("Could not install Volt {wasm}: Lapce runs offline");
        with_first_tab(&mut lapce, move |tab| {
            let listed = lapce_app::plugin::AvailableVoltData {
                info: RwSignal::new(info.clone()),
                icon: RwSignal::new(None),
                installing: RwSignal::new(false),
            };
            let plugin = &tab.plugin;
            plugin.all.update(|all| {
                all.insert(info.id(), listed.clone());
            });
            plugin.available.volts.update(|volts| {
                volts.insert(info.id(), listed);
            });
            plugin.install_volt(info);
        });
        lapce.wait_for("the message", |o| o.contains(&told));
        let installing = read_first_tab(&lapce, move |tab| {
            let all = tab.plugin.all.get_untracked();
            all[&id].installing.get_untracked()
        });
        assert!(!installing, "Install can be pressed again");
    }
    // Nor does it say so once it has been installed, for when it is uninstalled.
    let own = lapce.fixture.workspace().join("own");
    let volt = lapce_proxy::plugin::wasi::load_volt(&own).unwrap();
    let id = volt.id();
    let installing = read_first_tab(&lapce, move |tab| {
        let installing = tab.plugin.all.get_untracked()[&id].installing;
        installing.set(true);
        tab.plugin.volt_installed(&volt, &None);
        installing.get_untracked()
    });
    assert!(!installing, "it is installed");

    // From now on it is an update that fails, and the plugin stays installed.
    with_first_tab(&mut lapce, |tab| {
        let installed = tab.plugin.installed.get_untracked();
        let volt = installed.values().next().unwrap().meta.get_untracked();
        tab.plugin.install_volt(volt.info());
    });
    lapce.wait_for("the message", |o| {
        o.contains("Could not update Volt: Lapce runs offline")
    });
    let left = read_first_tab(&lapce, |tab| {
        let installed = tab.plugin.installed.get_untracked();
        let (id, volt) = installed.first().unwrap();
        let installing = tab.plugin.all.get_untracked()[id].installing;
        installing.set(true);
        tab.plugin.volt_removed(&volt.meta.get_untracked().info());
        installing.get_untracked()
    });
    assert!(!left, "one that is uninstalled can be installed again");
}

/// A repository with a.txt and sub/b.txt changed, of which Lapce opens sub.
fn a_folder_of_a_repository() -> Fixture {
    Fixture::new()
        .file("a.txt", "a\n")
        .file("sub/b.txt", "b\n")
        .git(
            "main",
            &[("a.txt", "changed\n"), ("sub/b.txt", "changed\n")],
        )
        .opens("sub")
}

fn a_folder_of_a_repository_lists_all_changes_where_they_are() {
    let mut lapce = Lapce::start(a_folder_of_a_repository());
    lapce.wait_for("the explorer's b.txt, modified", |o| {
        find_node(o, "TreeItem \"b.txt\"")
            .is_some_and(|row| description_of(row) == Some("modified"))
    });
    lapce.open_source_control();
    // The command line opens the real folder.
    let above = lapce.fixture.workspace();
    let above = [above.to_path_buf(), above.canonicalize().unwrap()]
        .map(|above| format!("Label value={:?}", above.display().to_string()));
    lapce.wait_for("both changes, and the folder of a.txt", |o| {
        has_node(o, "ListBoxOption \"b.txt\"")
            && subtree(o, "ListBoxOption \"a.txt\"").is_some_and(|row| {
                row.iter()
                    .any(|n| above.iter().any(|above| n.starts_with(above)))
            })
    });
}

fn a_commit_of_a_folder_of_a_repository_clears_the_list() {
    let mut lapce = Lapce::start(a_folder_of_a_repository());
    lapce.open_source_control();
    lapce.wait_for("both changes", |o| {
        has_node(o, "ListBoxOption \"a.txt\"")
            && has_node(o, "ListBoxOption \"b.txt\"")
    });
    let folder = lapce.fixture.workspace().to_path_buf();
    git_in(&folder, &["config", "user.name", "Fixture"]);
    git_in(
        &folder,
        &["config", "user.email", "fixture@example.invalid"],
    );
    with_first_tab(&mut lapce, |tab| {
        use floem::reactive::SignalUpdate;
        tab.source_control.message.set("Changes".to_string());
        tab.source_control.commit();
    });
    lapce.wait_for("no changes", |o| {
        !has_node(o, "ListBoxOption \"a.txt\"")
            && !has_node(o, "ListBoxOption \"b.txt\"")
            && has_node(o, "Button \"Source Control\" value=\"main\"")
    });
    assert_eq!(git_in(&folder, &["status", "--porcelain"]), "");
}

/// Commits all changes with another git while Lapce has `sub` of the repository open, and waits
/// for the list to be empty.
fn a_commit_by_another_git_clears_the_list(fixture: Fixture, repository: &str) {
    let repository = fixture.workspace().join(repository);
    let mut lapce = Lapce::start(fixture);
    lapce.open_source_control();
    lapce.wait_for("the change", |o| has_node(o, "ListBoxOption \"a.txt\""));
    git_in(&repository, &["commit", "--quiet", "-am", "Changes"]);
    lapce.wait_for("no change", |o| {
        !has_node(o, "ListBoxOption \"a.txt\"")
            && has_node(o, "Button \"Source Control\" value=\"main\"")
    });
}

fn a_commit_in_a_terminal_above_the_opened_folder_clears_the_list() {
    let fixture = Fixture::new()
        .file("a.txt", "a\n")
        .file("sub/b.txt", "b\n")
        .git("main", &[("a.txt", "changed\n")])
        .opens("sub");
    a_commit_by_another_git_clears_the_list(fixture, "");
}

fn a_commit_in_a_terminal_in_a_worktree_clears_the_list() {
    let fixture = Fixture::new()
        .file("first/a.txt", "a\n")
        .file("first/sub/b.txt", "b\n");
    let first = fixture.workspace().join("first");
    git_in(&first, &["init", "--quiet", "--initial-branch", "first"]);
    git_in(&first, &["add", "--all"]);
    git_in(&first, &["commit", "--quiet", "-m", "Files"]);
    let add = ["worktree", "add", "--quiet", "-b", "main", "../tree"];
    git_in(&first, &add);
    let fixture = fixture.file("tree/a.txt", "changed\n").opens("tree/sub");
    a_commit_by_another_git_clears_the_list(fixture, "tree");
}

fn a_branch_made_in_a_terminal_above_the_opened_folder_is_offered() {
    use floem::reactive::SignalWith;
    let mut lapce = Lapce::start(a_folder_of_a_repository());
    let branches = |lapce: &Lapce| {
        read_first_tab(lapce, |tab| {
            tab.source_control.branches.with_untracked(|b| b.len())
        })
    };
    lapce.wait_until_app("one branch", |lapce| branches(lapce) == 1);
    git_in(lapce.fixture.workspace(), &["branch", "feature/new"]);
    lapce.wait_until_app("two branches", |lapce| branches(lapce) == 2);
}

fn an_open_file_above_the_opened_folder_written_by_another_program_is_listed() {
    let mut lapce = Lapce::start(
        Fixture::new()
            .file("a.txt", "a\n")
            .file("sub/b.txt", "b\n")
            .git("main", &[])
            .opens("sub"),
    );
    let above = lapce.fixture.workspace().join("a.txt");
    let path = above.clone();
    with_first_tab(&mut lapce, move |tab| {
        use lapce_app::command::InternalCommand;
        tab.common
            .internal_command
            .send(InternalCommand::OpenFile { path });
    });
    lapce.wait_for("a.txt's tab", |o| has_node(o, "Tab \"a.txt\""));
    std::fs::write(above, "another program's\n").unwrap();
    lapce.open_source_control();
    lapce.wait_for("a.txt in the list", |o| {
        has_node(o, "ListBoxOption \"a.txt\"")
    });
}

fn a_checkout_in_a_folder_of_a_repository_shows_the_branch() {
    let fixture = Fixture::new()
        .file("sub/b.txt", "b\n")
        .git("main", &[])
        .opens("sub");
    git_in(fixture.workspace(), &["branch", "other"]);
    let mut lapce = Lapce::start(fixture);
    let branch = |name| format!("Button \"Source Control\" value=\"{name}\"");
    lapce.wait_for("the branch", |o| has_node(o, &branch("main")));
    with_first_tab(&mut lapce, |tab| {
        tab.common.proxy.git_checkout("other".to_string());
    });
    lapce.wait_for("the other branch", |o| has_node(o, &branch("other")));
}

fn a_save_above_the_folder_of_a_repository_is_listed() {
    let mut lapce = Lapce::start(
        Fixture::new()
            .file("a.txt", "a\n")
            .file("sub/b.txt", "b\n")
            .git("main", &[])
            .opens("sub"),
    );
    let above = lapce.fixture.workspace().join("a.txt");
    with_first_tab(&mut lapce, move |tab| {
        use lapce_app::command::InternalCommand;
        tab.common
            .internal_command
            .send(InternalCommand::OpenFile { path: above });
    });
    lapce.wait_for("a.txt's tab", |o| has_node(o, "Tab \"a.txt\""));
    lapce.focus_editor();
    lapce.type_text("x");
    save(&mut lapce);
    lapce.open_source_control();
    lapce.wait_for("a.txt in the list", |o| {
        has_node(o, "ListBoxOption \"a.txt\"")
    });
}

fn a_discard_outside_the_folder_of_a_repository_takes_its_row() {
    let mut lapce = Lapce::start(a_folder_of_a_repository());
    lapce.open_source_control();
    lapce.wait_for("both changes", |o| {
        has_node(o, "ListBoxOption \"a.txt\"")
            && has_node(o, "ListBoxOption \"b.txt\"")
    });
    discard_changes(&mut lapce, "a.txt");
    lapce.wait_for("b.txt alone", |o| {
        !has_node(o, "ListBoxOption \"a.txt\"")
            && has_node(o, "ListBoxOption \"b.txt\"")
    });
    assert_eq!(on_disk(&lapce, "a.txt").as_deref(), Some("a\n"));
    assert_eq!(on_disk(&lapce, "sub/b.txt").as_deref(), Some("changed\n"));
}

/// A repository that knows who commits, with changed.txt changed.
pub fn repository_to_commit_in() -> Fixture {
    let fixture = repository(true);
    let folder = fixture.workspace();
    git_in(folder, &["config", "user.name", "Fixture"]);
    git_in(folder, &["config", "user.email", "fixture@example.invalid"]);
    fixture
}

/// The text in the field for the commit's message.
pub fn commit_message(lapce: &Lapce) -> String {
    read_first_tab(lapce, |tab| {
        use floem::reactive::SignalGet;
        tab.source_control.message.get_untracked()
    })
}

/// Runs `then` right after a commit with the message `Mine`, before the proxy can answer.
pub fn commit_and(
    lapce: &mut Lapce,
    then: impl FnOnce(&lapce_app::source_control::SourceControlData) + Send + 'static,
) {
    lapce.wait_for("the change mark", |o| {
        has_node(o, "Button \"Source Control\" value=\"main*\"")
    });
    with_first_tab(lapce, move |tab| {
        use floem::reactive::SignalUpdate;
        tab.source_control.message.set("Mine\n".to_string());
        tab.source_control.commit();
        then(&tab.source_control);
    });
}

pub fn commits(lapce: &Lapce) -> String {
    git_in(lapce.fixture.workspace(), &["log", "--format=%s"])
}

fn a_refused_commit_keeps_its_message_and_undo_does_not_bring_a_made_ones_back() {
    let mut lapce = Lapce::start(repository_to_commit_in());
    let lock = lapce.fixture.workspace().join(".git/index.lock");
    std::fs::write(&lock, "").unwrap();
    commit_and(&mut lapce, |_| {});
    lapce.wait_for("the refusal", |o| o.contains("Git Commit failure"));
    assert_eq!(commit_message(&lapce), "Mine\n");
    assert_eq!(commits(&lapce), "fixture\n");

    std::fs::remove_file(&lock).unwrap();
    commit_and(&mut lapce, |_| {});
    lapce.wait_for("no change mark", |o| {
        has_node(o, "Button \"Source Control\" value=\"main\"")
    });
    assert_eq!(commit_message(&lapce), "");
    assert_eq!(commits(&lapce), "Mine\nfixture\n");

    lapce.open_source_control();
    with_first_tab(&mut lapce, |tab| {
        use floem::reactive::SignalUpdate;
        use lapce_app::{panel::kind::PanelKind, window_tab::Focus};
        tab.common.focus.set(Focus::Panel(PanelKind::SourceControl));
    });
    lapce.settle();
    lapce.press_command_key("z", &[]);
    lapce.settle();
    assert_eq!(commit_message(&lapce), "");
}

fn a_second_commit_before_the_first_is_made_is_not_sent() {
    let mut lapce = Lapce::start(repository_to_commit_in());
    commit_and(&mut lapce, |source_control| source_control.commit());
    lapce.wait_for("no change mark", |o| {
        has_node(o, "Button \"Source Control\" value=\"main\"")
    });
    pass_time(&mut lapce, 1000);
    assert_eq!(commits(&lapce), "Mine\nfixture\n");
}

fn what_is_typed_while_a_commit_is_made_stays() {
    let mut lapce = Lapce::start(repository_to_commit_in());
    commit_and(&mut lapce, |source_control| {
        use floem::reactive::SignalUpdate;
        source_control
            .message
            .update(|message| message.push_str("Next"));
    });
    lapce.wait_for("no change mark", |o| {
        has_node(o, "Button \"Source Control\" value=\"main\"")
    });
    assert_eq!(commit_message(&lapce), "Next");
    assert_eq!(commits(&lapce), "Mine\nfixture\n");
}

/// Does what Discard Changes does on the row of the changed file whose path ends in `name`.
fn discard_changes(lapce: &mut Lapce, name: &'static str) {
    discard_the(lapce, move |diff| diff.path().ends_with(name));
}

/// Does what Discard Changes does on the row of the change that `is` picks.
fn discard_the(
    lapce: &mut Lapce,
    is: impl Fn(&lapce_rpc::source_control::FileDiff) -> bool + Send + 'static,
) {
    use floem::reactive::SignalGet;
    use lapce_app::command::{CommandKind, LapceCommand, LapceWorkbenchCommand};
    with_first_tab(lapce, move |tab| {
        let diffs = tab.source_control.file_diffs.get_untracked();
        let (diff, _) = diffs.values().find(|(diff, _)| is(diff)).unwrap();
        tab.common.lapce_command.send(LapceCommand {
            kind: CommandKind::Workbench(
                LapceWorkbenchCommand::SourceControlDiscardTargetFileChanges,
            ),
            data: Some(serde_json::json!(diff)),
        });
    });
}

/// Runs the test `inner` with a trash of its own, and answers with the texts of the files in it.
/// On macOS the trash is the Finder's, which a test must not ask.
#[cfg(target_os = "linux")]
fn trashed_by(inner: &str) -> Vec<String> {
    let home = tempfile::tempdir().unwrap();
    let path = home.path().to_str().unwrap();
    let outcome =
        crate::run_in_child_with(inner, &[("HOME", path), ("XDG_DATA_HOME", path)]);
    assert!(outcome.is_ok(), "{}", outcome.unwrap_err());
    walkdir(&home.path().join("Trash/files"))
        .iter()
        .map(|file| std::fs::read_to_string(file).unwrap())
        .collect()
}

#[cfg(target_os = "linux")]
fn a_discard_of_a_new_file_above_the_opened_folder_trashes_that_file() {
    let trashed = trashed_by("inner_discards_a_new_file_above_the_opened_folder");
    assert_eq!(trashed, ["above\n"]);
}

#[cfg(target_os = "linux")]
fn inner_discards_a_new_file_above_the_opened_folder() {
    let mut lapce = Lapce::start(
        Fixture::new()
            .file("sub/a.txt", "a\n")
            .git(
                "main",
                &[("new.txt", "above\n"), ("sub/new.txt", "in it\n")],
            )
            .opens("sub"),
    );
    lapce.open_source_control();
    let rows = |o: &str| count_nodes(o, "ListBoxOption \"new.txt\"");
    lapce.wait_for("both new files", |o| rows(o) == 2);
    let above = lapce.fixture.workspace().file_name().unwrap();
    let above = std::path::Path::new(above).join("new.txt");
    let above = above.to_str().unwrap().to_string();
    discard_changes(&mut lapce, above.leak());
    lapce.wait_for("one new file", |o| rows(o) == 1);
    assert_eq!(on_disk(&lapce, "new.txt"), None);
    assert_eq!(on_disk(&lapce, "sub/new.txt").as_deref(), Some("in it\n"));
}

/// Runs git in `folder` and answers with what it prints.
pub fn git_in(folder: &std::path::Path, args: &[&str]) -> String {
    let output = std::process::Command::new("git")
        .args(["-c", "user.name=Fixture"])
        .args(["-c", "user.email=fixture@example.invalid"])
        .args(args)
        .current_dir(folder)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .start_for_output()
        .unwrap();
    assert!(output.status.success(), "git {args:?} failed: {output:?}");
    String::from_utf8(output.stdout).unwrap()
}

/// A repository where git has been told that dir/old.txt is now new.txt.
fn renamed_file() -> Fixture {
    let fixture = Fixture::new()
        .file("kept.txt", "kept\n")
        .file("dir/old.txt", "text\n")
        .git("main", &[]);
    git_in(fixture.workspace(), &["mv", "dir/old.txt", "new.txt"]);
    fixture
}

fn a_renamed_file_goes_by_its_new_name_and_tells_the_old() {
    let mut lapce = Lapce::start(renamed_file());
    lapce.wait_for("the explorer's new.txt, renamed", |o| {
        find_node(o, "TreeItem \"new.txt\"")
            .is_some_and(|row| description_of(row) == Some("renamed"))
    });
    lapce.open_source_control();
    let row = "ListBoxOption \"new.txt\"";
    let old = std::path::Path::new("dir").join("old.txt");
    // The outline escapes the backslash of a path on Windows.
    let from = format!("{:?}", format!("renamed from {}", old.display()));
    let outline = lapce.wait_for("Source Control's new.txt", |o| has_node(o, row));
    let node = node_line(&outline, row);
    assert!(node.contains(&format!(" description={from}")), "{node}");
    assert!(
        !has_node(&outline, "ListBoxOption \"old.txt\""),
        "{outline}"
    );
}

fn a_renamed_files_changes_are_those_since_the_old_file() {
    let fixture = renamed_file().file("new.txt", "text\nand more\n");
    let mut lapce = Lapce::start(fixture);
    lapce.open_source_control();
    let row = "ListBoxOption \"new.txt\"";
    let outline = lapce.wait_for("Source Control's new.txt", |o| has_node(o, row));
    let old = std::path::Path::new("dir").join("old.txt");
    let from = format!("{:?}", format!("renamed from {}, edited", old.display()));
    let node = node_line(&outline, row);
    assert!(node.contains(&format!(" description={from}")), "{node}");
    lapce.click_node(row);
    let sides = |o: &str| {
        has_node(o, "MultilineTextInput value=\"text\\n\"")
            && has_node(o, "MultilineTextInput value=\"text\\nand more\\n\"")
    };
    lapce.wait_for("the old file's text beside the new one's", sides);
    let fixture = lapce.fixture.clone();
    drop(lapce);
    let mut lapce = Lapce::start(fixture);
    lapce.wait_for("both after a restart", sides);
}

fn a_renamed_files_tooltip_tells_the_old_name() {
    let mut lapce = Lapce::start(renamed_file());
    lapce.open_source_control();
    let row = "ListBoxOption \"new.txt\"";
    lapce.wait_for("Source Control's new.txt", |o| has_node(o, row));
    let (x, y, _, h) = lapce.node_bounds(row);
    move_pointer(&mut lapce, x + 60.0, y + h / 2.0);
    pass_time(&mut lapce, 1000);
    let old = std::path::Path::new("dir").join("old.txt");
    let tip = format!("Renamed from {}", old.display());
    let tip = format!("Label value={tip:?}");
    lapce.wait_for("the tooltip", |o| has_node(o, &tip));
}

fn a_commit_of_a_renamed_file_has_both_its_names() {
    let mut lapce = Lapce::start(renamed_file());
    lapce.wait_for("the change mark", |o| {
        has_node(o, "Button \"Source Control\" value=\"main*\"")
    });
    let folder = lapce.fixture.workspace().to_path_buf();
    git_in(&folder, &["config", "user.name", "Fixture"]);
    git_in(
        &folder,
        &["config", "user.email", "fixture@example.invalid"],
    );
    with_first_tab(&mut lapce, |tab| {
        use floem::reactive::SignalUpdate;
        tab.source_control.message.set("Rename".to_string());
        tab.source_control.commit();
    });
    lapce.wait_for("no change mark", |o| {
        has_node(o, "Button \"Source Control\" value=\"main\"")
    });
    let commit = ["show", "--no-renames", "--name-status", "--format=%s"];
    assert_eq!(
        git_in(&folder, &commit),
        "Rename\n\nD\tdir/old.txt\nA\tnew.txt\n"
    );
    assert_eq!(git_in(&folder, &["status", "--porcelain"]), "");
}

#[cfg(target_os = "linux")]
fn discard_the_rename(lapce: &mut Lapce) {
    use lapce_rpc::source_control::FileDiffKind::Renamed;
    lapce.wait_for("the change mark", |o| {
        has_node(o, "Button \"Source Control\" value=\"main*\"")
    });
    discard_the(lapce, |diff| diff.kind() == Renamed);
}

#[cfg(target_os = "linux")]
fn a_discard_of_a_rename_trashes_the_new_file_and_restores_the_old() {
    assert_eq!(trashed_by("inner_discards_a_rename"), ["text\n"]);
}

#[cfg(target_os = "linux")]
fn inner_discards_a_rename() {
    let mut lapce = Lapce::start(renamed_file());
    discard_the_rename(&mut lapce);
    lapce.wait_for("no change mark", |o| {
        has_node(o, "Button \"Source Control\" value=\"main\"")
    });
    assert_eq!(on_disk(&lapce, "dir/old.txt").as_deref(), Some("text\n"));
    assert_eq!(on_disk(&lapce, "new.txt"), None);
    let folder = lapce.fixture.workspace();
    assert_eq!(git_in(folder, &["status", "--porcelain"]), "");
}

#[cfg(target_os = "linux")]
fn a_discard_of_a_rename_keeps_a_file_written_at_the_old_path_since() {
    let trashed = trashed_by("inner_discards_a_rename_with_the_old_path_taken");
    assert_eq!(trashed, ["text\n"]);
}

#[cfg(target_os = "linux")]
fn inner_discards_a_rename_with_the_old_path_taken() {
    let fixture = renamed_file().file("dir/old.txt", "another\n");
    let mut lapce = Lapce::start(fixture);
    discard_the_rename(&mut lapce);
    let folder = lapce.fixture.workspace().to_path_buf();
    lapce.wait_until_app("dir/old.txt modified and nothing else", move |_| {
        git_in(&folder, &["status", "--porcelain"]) == " M dir/old.txt\n"
    });
    assert_eq!(on_disk(&lapce, "dir/old.txt").as_deref(), Some("another\n"));
}

/// With HOME a file, there is no trash.
#[cfg(target_os = "linux")]
fn a_discard_of_a_rename_does_nothing_if_the_new_file_cannot_go_to_the_trash() {
    let home = tempfile::NamedTempFile::new().unwrap();
    let path = home.path().to_str().unwrap();
    let outcome = crate::run_in_child_with(
        "inner_discards_a_rename_without_a_trash",
        &[("HOME", path), ("XDG_DATA_HOME", path)],
    );
    assert!(outcome.is_ok(), "{}", outcome.unwrap_err());
}

#[cfg(target_os = "linux")]
fn inner_discards_a_rename_without_a_trash() {
    let mut lapce = Lapce::start(renamed_file());
    let folder = lapce.fixture.workspace().to_path_buf();
    discard_the_rename(&mut lapce);
    lapce.wait_for("the message", |o| o.contains("new.txt to the trash"));
    lapce.settle();
    assert_eq!(
        git_in(&folder, &["status", "--porcelain"]),
        "R  dir/old.txt -> new.txt\n"
    );
    assert_eq!(on_disk(&lapce, "new.txt").as_deref(), Some("text\n"));
}

fn a_git_stash_and_its_pop_keep_the_tabs_and_their_text() {
    let fixture = repository(false).file("staged.txt", "staged\n");
    let folder = fixture.workspace().to_path_buf();
    let git = move |args: &[&str]| git_in(&folder, args);
    git(&["add", "staged.txt"]);
    let mut lapce = Lapce::start(fixture.file("changed.txt", "after\n"));
    open_confirmed(&mut lapce, "changed.txt");
    open_confirmed(&mut lapce, "staged.txt");
    type_unsaved(&mut lapce, "NEW ");
    git(&["stash", "--quiet"]);
    lapce.wait_for("the stashed files", |o| has_node(o, &gone("staged.txt")));
    lapce.wait_until_app("changed.txt as committed", |lapce| {
        editors_on(lapce, "changed.txt")[0].text == "before\n"
    });
    git(&["stash", "pop", "--quiet"]);
    lapce.wait_for("staged.txt is back", |o| !has_node(o, &gone("staged.txt")));
    lapce.wait_until_app("changed.txt as it was", |lapce| {
        editors_on(lapce, "changed.txt")[0].text == "after\n"
    });
    assert_nothing_asked(&mut lapce);
    let staged = editors_on(&lapce, "staged.txt");
    assert_eq!(staged.len(), 1);
    assert!(staged[0].changed);
    assert_eq!(staged[0].text, "NEW staged\n");
    assert_eq!(on_disk(&lapce, "staged.txt").as_deref(), Some("staged\n"));
}

/// Puts a folder in the file's place, so that no save of it can be written.
pub fn replace_with_a_folder(lapce: &mut Lapce, name: &str) {
    let path = lapce.fixture.workspace().join(name);
    std::fs::remove_file(&path).unwrap();
    std::fs::create_dir(&path).unwrap();
}

fn a_save_that_fails_says_so_and_the_file_stays_changed() {
    let mut lapce = Lapce::start(two_files());
    open_confirmed(&mut lapce, "a.txt");
    type_unsaved(&mut lapce, "NEW ");
    replace_with_a_folder(&mut lapce, "a.txt");
    save(&mut lapce);
    lapce.wait_for("a message about a.txt", |o| o.contains("Can't save"));
    let messages = messages(&lapce);
    assert!(messages[0].contains("a.txt"), "{messages:?}");
    let editors = editors_on(&lapce, "a.txt");
    assert_eq!(editors.len(), 1);
    assert!(editors[0].changed && editors[0].text == "NEW alpha\n");
}

fn an_autosave_that_keeps_failing_says_so_once() {
    // A file that never was on disk, which autosave writes, with its path taken by a folder.
    let fixture = Fixture::new().file("a.txt", "alpha\n");
    let new = fixture.workspace().join("new.txt");
    let mut lapce = Lapce::start(autosaving(fixture));
    open_path(&mut lapce, new.clone());
    std::fs::create_dir(&new).unwrap();
    // Without a click, which could close the message.
    for _ in 0..4 {
        lapce.type_text("x");
        lapce.settle();
        pass_autosaves(&mut lapce);
    }
    assert_eq!(messages(&lapce).len(), 1, "{:?}", messages(&lapce));
    std::fs::remove_dir(&new).unwrap();
    lapce.press_command_key("s", &[]);
    wait_saved(&mut lapce, "new.txt", "xxxx");
}

fn a_search_builds_the_files_that_show() {
    const FILES: usize = 120;
    let mut fixture = Fixture::new();
    for file in 0..FILES {
        fixture = fixture.file(&format!("dir/f{file}.txt"), "needle\nneedle\n");
    }
    let mut lapce = Lapce::start(fixture);
    lapce.settle();
    lapce.run_command("Toggle Search Focus");
    lapce.type_keys("needle");
    let found = |lapce: &Lapce| {
        read_first_tab(lapce, |tab| {
            use floem::reactive::SignalWith;
            tab.global_search.search_result.with_untracked(|r| r.len())
        })
    };
    lapce.wait_for("a file is listed", |o| has_node(o, "Label value=\"f"));
    lapce.settle();
    assert_eq!(found(&lapce), FILES);
    let last = read_first_tab(&lapce, |tab| {
        use floem::reactive::SignalWith;
        let result = tab.global_search.search_result;
        let last = result.with_untracked(|r| r.keys().last().cloned());
        last.unwrap().file_name().unwrap().to_owned()
    });
    let last = format!("Label value={last:?}");
    let built = |outline: &str| {
        let files = nodes(outline).filter(|n| n.starts_with("Label value=\"f"));
        files.count()
    };
    let outline = lapce.snapshot();
    let count = built(&outline);
    assert!((2..FILES / 2).contains(&count), "{count} of {FILES} files");
    assert!(!has_node(&outline, &last), "{last} is not in view");
    let first = nodes(&outline).find(|n| n.starts_with("Label value=\"f"));
    let (x, y, w, h) = first.and_then(bounds).unwrap();
    turn_wheel(&lapce, x + w / 2.0, y + h / 2.0, 0.0, -1000.0);
    lapce.settle();
    let outline = lapce.snapshot();
    let count = built(&outline);
    assert!(
        (2..FILES / 2).contains(&count),
        "{count} of {FILES} at the end"
    );
    assert!(has_node(&outline, &last), "{last} at the end");
}

/// Drags from the middle of one box to `part` of the width of another.
pub fn drag(
    lapce: &mut Lapce,
    from: (f64, f64, f64, f64),
    to: (f64, f64, f64, f64),
    part: f64,
) {
    drag_and(lapce, from, to, part, |_| {});
}

/// [`drag`], with `before_drop` run when the pointer has arrived and is still down.
fn drag_and(
    lapce: &mut Lapce,
    from: (f64, f64, f64, f64),
    to: (f64, f64, f64, f64),
    part: f64,
    before_drop: impl FnOnce(&mut Lapce),
) {
    let (x, y) = (from.0 + from.2 / 2.0, from.1 + from.3 / 2.0);
    let (to_x, to_y) = (to.0 + to.2 * part, to.1 + to.3 / 2.0);
    move_pointer(lapce, x, y);
    lapce.pointer_down("primary", x, y);
    for step in 1..=10 {
        let along = f64::from(step) / 10.0;
        move_pointer(lapce, x + (to_x - x) * along, y + (to_y - y) * along);
    }
    before_drop(lapce);
    move_pointer(lapce, to_x + 1.0, to_y);
    lapce.pointer_up("primary", to_x + 1.0, to_y);
    lapce.settle();
}

fn an_editor_tab_dropped_on_another_goes_beside_it() {
    let fixture = ["a.txt", "b.txt", "c.txt"]
        .iter()
        .fold(Fixture::new(), |fixture, name| fixture.file(name, "text\n"));
    let mut lapce = Lapce::start(fixture);
    for name in ["a.txt", "b.txt", "c.txt"] {
        open_confirmed(&mut lapce, name);
        lapce.settle();
    }
    let tabs = |lapce: &mut Lapce| -> Vec<String> {
        let outline = lapce.snapshot();
        let tabs = nodes(&outline).filter(|node| node.starts_with("Tab "));
        tabs.map(|tab| tab.split('"').nth(1).unwrap().to_owned())
            .collect()
    };
    assert_eq!(tabs(&mut lapce), ["a.txt", "b.txt", "c.txt"]);
    for (dragged, onto, part, order) in [
        ("a.txt", "c.txt", 0.75, ["b.txt", "c.txt", "a.txt"]),
        ("a.txt", "b.txt", 0.25, ["a.txt", "b.txt", "c.txt"]),
    ] {
        let from = lapce.node_bounds(&format!("Tab {dragged:?}"));
        let to = lapce.node_bounds(&format!("Tab {onto:?}"));
        drag(&mut lapce, from, to, part);
        assert_eq!(tabs(&mut lapce), order, "{dragged} onto {onto}");
    }
}

fn a_window_tab_dropped_on_another_goes_beside_it() {
    let mut lapce = Lapce::start(two_files());
    lapce.settle();
    let folder = lapce.fixture.workspace().file_name().unwrap().to_owned();
    lapce.run_command("Create New Window Tab");
    lapce.settle();
    let have_a_folder = |lapce: &Lapce| -> Vec<bool> {
        lapce.with_headless(|lapce| {
            use floem::reactive::SignalGet;
            let windows = lapce.app_data.windows.get_untracked();
            let tabs = windows.values().next().unwrap().window_tabs.get_untracked();
            tabs.iter()
                .map(|(_, tab)| tab.workspace.path.is_some())
                .collect()
        })
    };
    assert_eq!(have_a_folder(&lapce), [true, false]);
    let from = lapce.node_bounds(&format!("Tab {folder:?}"));
    let to = lapce.node_bounds("Tab \"New Tab\"");
    drag(&mut lapce, from, to, 0.9);
    assert_eq!(have_a_folder(&lapce), [false, true]);
}

/// Drags the tab of `dragged` onto `onto`, closes it there with the keyboard, and lets go.
fn close_an_editor_tab_while_dragged(dragged: &str, onto: &str) {
    let names = ["a.txt", "b.txt", "c.txt"];
    let fixture = names
        .iter()
        .fold(Fixture::new(), |fixture, name| fixture.file(name, "text\n"));
    let mut lapce = Lapce::start(fixture);
    for name in names {
        open_confirmed(&mut lapce, name);
        lapce.settle();
    }
    let from = lapce.node_bounds(&format!("Tab {dragged:?}"));
    let to = match onto {
        "a tab" => lapce.node_bounds("Tab \"a.txt\""),
        "the editor's middle" => (550.0, 180.0, 0.0, 0.0),
        _ => (780.0, 180.0, 0.0, 0.0),
    };
    drag_and(&mut lapce, from, to, 0.25, |lapce| {
        lapce.press_command_key("w", &[]);
        lapce.settle();
    });
    let outline = lapce.snapshot();
    let tabs: Vec<_> = nodes(&outline)
        .filter(|node| node.starts_with("Tab "))
        .map(|tab| tab.split('"').nth(1).unwrap())
        .collect();
    let rest: Vec<_> = names.into_iter().filter(|n| *n != dragged).collect();
    assert_eq!(tabs, rest);
    let groups = read_first_tab(&lapce, |tab| {
        use floem::reactive::SignalWith;
        tab.main_split.editor_tabs.with_untracked(|tabs| tabs.len())
    });
    assert_eq!(groups, 1);

    // The editor takes the pointer again: the caret goes to the end of the text.
    lapce.click_node("Tab \"a.txt\"");
    lapce.settle();
    with_first_tab(&mut lapce, |tab| {
        use floem::reactive::{SignalGet, SignalUpdate};
        use lapce_core::cursor::CursorAffinity;
        let editor = tab.main_split.active_editor.get_untracked().unwrap();
        editor.cursor().update(|cursor| {
            cursor.set_offset(0, CursorAffinity::Backward, false, false)
        });
    });
    lapce.click_at(700.0, 250.0);
    lapce.settle();
    lapce.type_text("end");
    lapce.settle();
    let text = lapce.document_text("a.txt");
    assert_eq!(text.as_deref(), Some("text\nend"));
}

fn an_editor_tab_closed_while_dragged_onto_a_tab_moves_nothing() {
    close_an_editor_tab_while_dragged("c.txt", "a tab");
}

fn an_editor_tab_closed_while_dragged_onto_an_editor_moves_nothing() {
    close_an_editor_tab_while_dragged("c.txt", "the editor's middle");
}

fn an_editor_tab_closed_while_dragged_onto_an_editors_edge_moves_nothing() {
    close_an_editor_tab_while_dragged("c.txt", "the editor's right");
}

fn an_editor_tab_closed_while_dragged_moves_no_other() {
    close_an_editor_tab_while_dragged("b.txt", "the editor's right");
}

fn a_window_tab_closed_while_dragged_moves_nothing() {
    const DRAGGED: usize = 1;
    let mut lapce = Lapce::start(two_files());
    lapce.settle();
    for _ in 0..2 {
        lapce.run_command("Create New Window Tab");
        lapce.settle();
    }
    let ids = |lapce: &Lapce| {
        lapce.with_headless(|lapce| {
            use floem::reactive::SignalGet;
            let windows = lapce.app_data.windows.get_untracked();
            let window = windows.values().next().unwrap();
            let tabs = window.window_tabs.get_untracked();
            let ids: Vec<_> =
                tabs.iter().map(|(_, tab)| tab.window_tab_id).collect();
            (ids, window.active.get_untracked())
        })
    };
    let (mut before, _) = ids(&lapce);
    let folder = lapce.fixture.workspace().file_name().unwrap().to_owned();
    let to = lapce.node_bounds(&format!("Label value={folder:?}"));
    let outline = lapce.snapshot();
    let from = nodes(&outline)
        .filter(|node| node.starts_with("Label value=\"New Tab\""))
        .nth(DRAGGED - 1)
        .and_then(bounds)
        .unwrap();
    let mut active = 0;
    drag_and(&mut lapce, from, to, 0.1, |lapce| {
        lapce.with_app(move |app| {
            use floem::reactive::SignalGet;
            use lapce_app::command::WindowCommand;
            let windows = app.windows.get_untracked();
            let window = windows.values().next().unwrap();
            window
                .common
                .window_command
                .send(WindowCommand::CloseWorkspaceTab {
                    index: Some(DRAGGED),
                });
        });
        lapce.settle();
        active = ids(lapce).1;
    });
    before.remove(DRAGGED);
    assert_eq!(ids(&lapce), (before, active));
}

fn a_file_dropped_over_an_editor_opens() {
    let mut lapce = Lapce::start(two_files());
    open_confirmed(&mut lapce, "a.txt");
    lapce.settle();
    let outside = tempfile::tempdir().unwrap();
    let path = outside.path().join("dropped.txt");
    std::fs::write(&path, "from outside\n").unwrap();
    assert_eq!(count_nodes(&lapce.snapshot(), "Tab \"dropped.txt\""), 0);
    let dropped = path.clone();
    lapce.with_headless(move |lapce| {
        let window = lapce.app.windows()[0];
        // Over the text of a.txt.
        let position = floem::kurbo::Point::new(500.0, 200.0);
        lapce.app.drop_files(window, position, [dropped]);
    });
    lapce.wait_for("the dropped file is open", |o| {
        has_node(o, "Tab \"dropped.txt\"")
    });
    let text = lapce.document_text(path.to_str().unwrap());
    assert_eq!(text.as_deref(), Some("from outside\n"));
}

/// Renames `from` to `to`, both relative to the workspace, as the explorer does.
pub fn rename(lapce: &mut Lapce, from: &str, to: &str) {
    ask_for_rename(lapce, from, to);
    let workspace = lapce.fixture.workspace().to_path_buf();
    let (from, to) = (workspace.join(from), workspace.join(to));
    lapce.wait_until("the file is renamed", || !from.exists() && to.exists());
}

fn ask_for_rename(lapce: &mut Lapce, from: &str, to: &str) {
    let workspace = lapce.fixture.workspace();
    let (current_path, new_path) = (workspace.join(from), workspace.join(to));
    with_first_tab(lapce, move |tab| {
        use lapce_app::command::InternalCommand;
        tab.common
            .internal_command
            .send(InternalCommand::FinishRenamePath {
                current_path,
                new_path,
            });
    });
}

/// Types `text` at the start of the active editor's file `name`, saves it, and checks the disk.
fn type_and_save(lapce: &mut Lapce, name: &str, text: &str) {
    type_unsaved(lapce, text);
    let after = active_editor_text(lapce);
    save(lapce);
    assert_eq!(
        on_disk(lapce, name).as_deref(),
        Some(after.as_str()),
        "{name}"
    );
    assert!(
        !editors_on(lapce, name)[0].changed,
        "{name} has no unsaved text"
    );
}

/// Writes `name` as another program does, and waits until its editor shows it.
pub fn write_from_outside(lapce: &mut Lapce, name: &str, text: &str) {
    std::fs::write(lapce.fixture.workspace().join(name), text).unwrap();
    let (name, text) = (name.to_string(), text.to_string());
    lapce.wait_until_app(&format!("{name} shows {text:?}"), move |lapce| {
        let (name, text) = (name.clone(), text.clone());
        read_first_tab(lapce, move |tab| {
            use floem::reactive::SignalWith;
            tab.main_split.editors.with_editors_untracked(|editors| {
                editors.values().all(|editor| {
                    let doc = editor.doc();
                    let is_it = doc.content.with_untracked(|content| {
                        content.path().is_some_and(|path| path.ends_with(&name))
                    });
                    !is_it || doc.buffer.with_untracked(|b| b.to_string()) == text
                })
            })
        })
    });
}

/// Saves the active untitled file to `name`, as the file dialog's answer does.
pub fn save_untitled_as(lapce: &mut Lapce, name: &str) {
    let path = lapce.fixture.workspace().join(name);
    with_first_tab(lapce, move |tab| {
        use floem::reactive::SignalGet;
        let editor = tab.main_split.active_editor.get_untracked().unwrap();
        tab.main_split.save_as(editor.doc(), path, || {});
    });
}

fn renaming_an_open_file_keeps_its_editors_and_a_restart_opens_it() {
    rename_and_restart(false);
}

fn renaming_a_file_with_unsaved_text_keeps_it_over_a_restart() {
    rename_and_restart(true);
}

fn rename_and_restart(unsaved: bool) {
    let mut lapce = Lapce::start(two_files());
    open_confirmed(&mut lapce, "a.txt");
    lapce.run_command("Split Vertical");
    if unsaved {
        type_unsaved(&mut lapce, "NEW ");
    }
    let before = editors_on(&lapce, "a.txt");
    rename(&mut lapce, "a.txt", "z.txt");
    assert_eq!(editors_on(&lapce, "z.txt"), before);
    assert!(editors_on(&lapce, "a.txt").is_empty());
    let fixture = lapce.fixture.clone();
    drop(lapce);
    let mut lapce = Lapce::start(fixture);
    lapce.settle();
    let outline = lapce.snapshot();
    assert!(
        !has_node(&outline, &gone("z.txt")),
        "z.txt is there: {outline}"
    );
    let after = editors_on(&lapce, "z.txt");
    assert_eq!(after.len(), 2, "after a restart");
    let text = &before[0].text;
    assert!(
        after
            .iter()
            .all(|e| e.changed == unsaved && e.text == *text)
    );
    lapce.focus_editor();
    type_and_save(&mut lapce, "z.txt", "x");
}

fn a_renamed_file_can_be_undone_and_saved_each_time() {
    let mut lapce = Lapce::start(two_files());
    open_confirmed(&mut lapce, "a.txt");
    type_unsaved(&mut lapce, "NEW ");
    rename(&mut lapce, "a.txt", "z.txt");
    lapce.focus_editor();
    lapce.press_command_key("z", &[]);
    lapce.settle();
    assert_eq!(editors_on(&lapce, "z.txt")[0].text, "alpha\n", "undone");
    for text in ["one ", "two "] {
        type_and_save(&mut lapce, "z.txt", text);
    }
    assert_eq!(on_disk(&lapce, "a.txt"), None, "nothing under the old name");
}

fn a_renamed_file_opened_from_the_explorer_is_the_same_one() {
    let mut lapce = Lapce::start(two_files());
    open_confirmed(&mut lapce, "a.txt");
    type_unsaved(&mut lapce, "NEW ");
    rename(&mut lapce, "a.txt", "z.txt");
    open_confirmed(&mut lapce, "b.txt");
    let z = lapce.fixture.workspace().join("z.txt");
    open_path(&mut lapce, z);
    let editors = editors_on(&lapce, "z.txt");
    assert_eq!(editors.len(), 1, "one tab");
    assert_eq!(editors[0].text, "NEW alpha\n");
    for text in ["one ", "two "] {
        type_and_save(&mut lapce, "z.txt", text);
    }
}

fn a_new_file_under_the_old_name_is_another_file() {
    let mut lapce = Lapce::start(two_files());
    open_confirmed(&mut lapce, "a.txt");
    type_unsaved(&mut lapce, "NEW ");
    rename(&mut lapce, "a.txt", "z.txt");
    let a = lapce.fixture.workspace().join("a.txt");
    std::fs::write(&a, "another\n").unwrap();
    // Long enough for a report of the old name to have come.
    lapce.wait_for("a.txt in the explorer", |o| {
        has_node(o, "Label value=\"a.txt\"")
    });
    assert_eq!(editors_on(&lapce, "z.txt")[0].text, "NEW alpha\n");
    open_path(&mut lapce, a);
    assert_eq!(editors_on(&lapce, "a.txt")[0].text, "another\n");
    type_and_save(&mut lapce, "a.txt", "x");
    assert_eq!(editors_on(&lapce, "z.txt")[0].text, "NEW alpha\n");
}

fn another_programs_text_reaches_a_renamed_file() {
    let mut lapce = Lapce::start(two_files());
    open_confirmed(&mut lapce, "a.txt");
    rename(&mut lapce, "a.txt", "z.txt");
    for text in ["theirs\n", "theirs again\n"] {
        write_from_outside(&mut lapce, "z.txt", text);
    }
    type_and_save(&mut lapce, "z.txt", "x");
}

fn the_files_of_a_renamed_folder_are_the_same_ones() {
    rename_a_folder(false);
}

fn the_unsaved_files_of_a_renamed_folder_are_the_same_ones() {
    rename_a_folder(true);
}

fn rename_a_folder(unsaved: bool) {
    let fixture = two_files().file("dir/deep/c.txt", "c\n");
    let mut lapce = Lapce::start(fixture);
    let c = lapce.fixture.workspace().join("dir/deep/c.txt");
    open_path(&mut lapce, c);
    if unsaved {
        type_unsaved(&mut lapce, "NEW ");
    }
    let before = editors_on(&lapce, "dir/deep/c.txt");
    rename(&mut lapce, "dir", "moved");
    assert_eq!(editors_on(&lapce, "moved/deep/c.txt"), before);
    let c = lapce.fixture.workspace().join("moved/deep/c.txt");
    open_path(&mut lapce, c);
    assert_eq!(editors_on(&lapce, "moved/deep/c.txt").len(), 1);
    for text in ["one ", "two "] {
        type_and_save(&mut lapce, "moved/deep/c.txt", text);
    }
    write_from_outside(&mut lapce, "moved/deep/c.txt", "theirs\n");
}

fn an_untitled_file_is_the_same_one_once_saved() {
    let mut lapce = Lapce::start(two_files());
    open_an_untitled_file(&mut lapce);
    type_unsaved(&mut lapce, "NEW ");
    save_untitled_as(&mut lapce, "z.txt");
    wait_saved(&mut lapce, "z.txt", "NEW ");
    write_from_outside(&mut lapce, "z.txt", "theirs\n");
    let z = lapce.fixture.workspace().join("z.txt");
    open_path(&mut lapce, z);
    assert_eq!(editors_on(&lapce, "z.txt").len(), 1, "one tab");
    for text in ["one ", "two "] {
        type_and_save(&mut lapce, "z.txt", text);
    }
}

fn autosave_writes_a_renamed_file_under_its_new_name() {
    let mut lapce = Lapce::start(autosaving(two_files()));
    open_confirmed(&mut lapce, "a.txt");
    rename(&mut lapce, "a.txt", "z.txt");
    for text in ["NEW alpha\n", "NEW NEW alpha\n"] {
        type_unsaved(&mut lapce, "NEW ");
        pass_autosaves(&mut lapce);
        wait_saved(&mut lapce, "z.txt", text);
    }
    assert_eq!(on_disk(&lapce, "a.txt"), None);
    assert!(!has_node(&lapce.snapshot(), &gone("z.txt")));
}

fn a_rename_to_the_name_of_a_closed_file_takes_its_place() {
    let mut lapce = Lapce::start(two_files());
    open_confirmed(&mut lapce, "b.txt");
    close_focused_editor(&mut lapce);
    std::fs::remove_file(lapce.fixture.workspace().join("b.txt")).unwrap();
    lapce.wait_for("b.txt gone from the explorer", |o| {
        !has_node(o, "Label value=\"b.txt\"")
    });
    open_confirmed(&mut lapce, "a.txt");
    rename(&mut lapce, "a.txt", "b.txt");
    let b = lapce.fixture.workspace().join("b.txt");
    open_path(&mut lapce, b);
    let editors = editors_on(&lapce, "b.txt");
    assert_eq!(editors.len(), 1);
    assert_eq!(editors[0].text, "alpha\n");
    for text in ["one ", "two "] {
        type_and_save(&mut lapce, "b.txt", text);
    }
}

fn a_rename_to_the_name_of_an_open_file_is_refused() {
    let mut lapce = Lapce::start(two_files());
    let new = lapce.fixture.workspace().join("new.txt");
    open_path(&mut lapce, new.clone());
    type_unsaved(&mut lapce, "NEW");
    open_confirmed(&mut lapce, "a.txt");
    type_new_name(&mut lapce, "new.txt");
    assert!(!new.exists(), "a.txt is not renamed");
    assert_eq!(on_disk(&lapce, "a.txt").as_deref(), Some("alpha\n"));
    assert_eq!(editors_on(&lapce, "a.txt")[0].text, "alpha\n");
    assert_eq!(editors_on(&lapce, "new.txt")[0].text, "NEW");
    assert!(naming(&lapce), "the naming goes on");
    let outline = lapce.snapshot();
    assert!(outline.contains("is open in a tab"), "why; {outline}");
}

fn a_rename_that_fails_changes_nothing() {
    let mut lapce = Lapce::start(two_files());
    open_confirmed(&mut lapce, "a.txt");
    type_unsaved(&mut lapce, "NEW ");
    let before = editors_on(&lapce, "a.txt");
    ask_for_rename(&mut lapce, "a.txt", "b.txt");
    lapce.settle();
    assert_eq!(editors_on(&lapce, "a.txt"), before);
    assert_eq!(on_disk(&lapce, "b.txt").as_deref(), Some("beta\n"));
    type_and_save(&mut lapce, "a.txt", "x");
    write_from_outside(&mut lapce, "a.txt", "theirs\n");
}

#[cfg(unix)]
fn a_file_renamed_in_a_linked_workspace_stays_in_it() {
    let fixture = two_files();
    let linked = fixture.workspace().to_path_buf();
    let real = fixture.profile().join("workspace");
    std::fs::rename(&linked, &real).unwrap();
    std::os::unix::fs::symlink(&real, &linked).unwrap();
    let mut lapce = Lapce::start(fixture);
    open_confirmed(&mut lapce, "a.txt");
    rename(&mut lapce, "a.txt", "z.txt");
    let path = read_first_tab(&lapce, |tab| {
        use floem::reactive::{SignalGet, SignalWith};
        let editor = tab.main_split.active_editor.get_untracked().unwrap();
        let content = editor.doc().content;
        content.with_untracked(|content| content.path().cloned())
    });
    assert_eq!(path, Some(linked.join("z.txt")));
    write_from_outside(&mut lapce, "z.txt", "theirs\n");
    type_and_save(&mut lapce, "z.txt", "x");
    let lapce = restart(lapce);
    assert_eq!(editors_on(&lapce, "z.txt")[0].text, "xtheirs\n");
}

fn a_language_server_is_told_of_a_rename_as_a_close_and_an_open() {
    use crate::language_server::Script;
    let mut lapce = Lapce::start(two_files().language_server(Script::new()));
    open_confirmed(&mut lapce, "a.txt");
    let uri = |name: &str| {
        let path = lapce.fixture.workspace().join(name);
        url::Url::from_file_path(path).unwrap().to_string()
    };
    let (old, new) = (uri("a.txt"), uri("z.txt"));
    let fixture = lapce.fixture.clone();
    let sent = move |method: &str, uri: &str| {
        fixture.server_received().into_iter().position(|m| {
            m["method"] == format!("textDocument/{method}")
                && m["params"]["textDocument"]["uri"] == uri
        })
    };
    lapce.wait_until("a.txt opened", || sent("didOpen", &old).is_some());
    type_unsaved(&mut lapce, "NEW ");
    rename(&mut lapce, "a.txt", "z.txt");
    lapce.wait_until("z.txt opened", || sent("didOpen", &new).is_some());
    let closed = sent("didClose", &old).expect("a.txt closed");
    let opened = sent("didOpen", &new).unwrap();
    assert!(closed < opened, "closed at {closed}, opened at {opened}");
    let text =
        lapce.fixture.server_received()[opened]["params"]["textDocument"]["text"]
            .clone();
    assert_eq!(text, "NEW alpha\n", "with its unsaved text");
    type_unsaved(&mut lapce, "x");
    let fixture = lapce.fixture.clone();
    let after = move || {
        let mut all = fixture.server_received().split_off(opened);
        all.retain(|m| {
            let method = m["method"].as_str().unwrap_or_default();
            method.starts_with("textDocument/did")
        });
        all
    };
    lapce.wait_until("the change is sent", || after().len() > 1);
    let after: Vec<_> = after()
        .into_iter()
        .map(|mut m| {
            let params = m["params"].take();
            assert_eq!(params["textDocument"]["uri"], new);
            let version = params["textDocument"]["version"].as_i64().unwrap();
            let text = params["contentChanges"][0]["text"].clone();
            (m["method"].take(), version, text)
        })
        .collect();
    let version = after[0].1;
    let change = (
        json!("textDocument/didChange"),
        version + 1,
        json!("xNEW alpha\n"),
    );
    assert_eq!(after[1..], [change], "after the open");
}

fn a_closed_file_that_changed_shows_its_new_text_when_opened_again() {
    let mut lapce = Lapce::start(two_files());
    open_confirmed(&mut lapce, "a.txt");
    close_focused_editor(&mut lapce);
    let a = lapce.fixture.workspace().join("a.txt");
    std::fs::write(&a, "theirs\n").unwrap();
    lapce.wait_until_app("the new text", |lapce| {
        lapce.document_text("a.txt").as_deref() == Some("theirs\n")
    });
    open_path(&mut lapce, a);
    assert_eq!(editors_on(&lapce, "a.txt")[0].text, "theirs\n");
    // After a rename too.
    rename(&mut lapce, "a.txt", "z.txt");
    close_focused_editor(&mut lapce);
    let z = lapce.fixture.workspace().join("z.txt");
    std::fs::write(&z, "theirs again\n").unwrap();
    lapce.wait_until_app("the new text", |lapce| {
        lapce.document_text("z.txt").as_deref() == Some("theirs again\n")
    });
    open_path(&mut lapce, z);
    assert_eq!(editors_on(&lapce, "z.txt")[0].text, "theirs again\n");
}

/// Renames the active editor's file by the explorer's naming box.
fn type_new_name(lapce: &mut Lapce, name: &str) {
    lapce.run_command("Rename File");
    lapce.press_command_key("a", &[]);
    lapce.type_text(name);
    lapce.press_key("Enter", &[]);
    lapce.settle();
}

/// How far the tab of `name` reaches out of its strip at either end.
fn out_of_the_strip(lapce: &mut Lapce, name: &str) -> f64 {
    let outline = lapce.snapshot();
    let place = |node: &str| find_node(&outline, node).and_then(bounds).unwrap();
    let (before, _, width, _) = place("Button \"Next Tab\"");
    let (after, ..) = place("Button \"Split Horizontally\"");
    let (left, _, tab_width, _) = place(&format!("Tab \"{name}\""));
    (before + width - left)
        .max(left + tab_width - after)
        .max(0.0)
}

/// Opens ten files, and looks after each.
fn open_ten_files(look: impl Fn(&mut Lapce, &str)) -> Lapce {
    let names: Vec<String> = (0..10).map(|n| format!("file{n}.txt")).collect();
    let files = names
        .iter()
        .map(String::as_str)
        .chain(["new.txt", "other.txt"]);
    let files = files.fold(Fixture::new(), |f, n| f.file(n, "a\n"));
    let mut lapce = Lapce::start(files);
    for name in &names {
        open_confirmed(&mut lapce, name);
        lapce.settle();
        look(&mut lapce, name);
    }
    lapce
}

fn the_tab_strip_follows_a_file_that_opens() {
    let mut lapce = open_ten_files(|lapce, name| {
        assert_eq!(out_of_the_strip(lapce, name), 0.0, "{name}");
    });
    // A strip that is scrolled by hand stays.
    turn_wheel(&lapce, 450.0, 50.0, 0.0, 100.0);
    lapce.settle();
    let away = out_of_the_strip(&mut lapce, "file9.txt");
    assert!(away > 100.0, "scrolled to its start: {away}");
    lapce.type_text("x");
    lapce.settle();
    assert_eq!(out_of_the_strip(&mut lapce, "file9.txt"), away);
}

/// Opens the file at `front` from the tree, scrolls the strip until its tab is out of sight, and
/// gives the file a longer name.
fn the_front_tab_grows_out_of_sight(front: usize, turn: f32) {
    let mut lapce = open_ten_files(|_, _| ());
    let name = format!("file{front}.txt");
    // The row is wider than its panel.
    let row = find_node(&lapce.snapshot(), &format!("TreeItem \"{name}\""))
        .and_then(bounds);
    let (left, top, ..) = row.unwrap();
    lapce.click_at(left + 80.0, top + 10.0);
    lapce.settle();
    assert_eq!(out_of_the_strip(&mut lapce, &name), 0.0);
    turn_wheel(&lapce, 450.0, 50.0, 0.0, turn);
    lapce.settle();
    let away = out_of_the_strip(&mut lapce, &name);
    assert!(away > 100.0, "{away}");
    let left = left_of_tab(&mut lapce, &name);
    let longer = format!("a_name_longer_than_file{front}.txt");
    type_new_name(&mut lapce, &longer);
    let tab = format!("Tab \"{longer}\" selected");
    lapce.wait_for("the new name", |o| has_node(o, &tab));
    lapce.settle();
    // The strip is on whole pixels, and a tab's edge need not be.
    let moved = left_of_tab(&mut lapce, &longer) - left;
    assert!(moved.abs() < 1.0, "moved by {moved}");
}

fn the_tab_strip_stays_as_the_front_tab_grows_out_of_sight_to_the_right() {
    the_front_tab_grows_out_of_sight(9, 100.0);
}

fn the_tab_strip_stays_as_the_front_tab_grows_out_of_sight_to_the_left() {
    the_front_tab_grows_out_of_sight(0, -100.0);
}

/// The left edge of the tab of `name`.
fn left_of_tab(lapce: &mut Lapce, name: &str) -> f64 {
    let outline = lapce.snapshot();
    let tab = find_node(&outline, &format!("Tab \"{name}\""));
    tab.and_then(bounds).unwrap().0
}

fn the_tab_strip_stays_as_a_tab_before_the_front_one_closes() {
    let mut lapce = open_ten_files(|_, _| ());
    turn_wheel(&lapce, 450.0, 50.0, 0.0, 100.0);
    lapce.settle();
    let left = left_of_tab(&mut lapce, "file0.txt");
    assert!(out_of_the_strip(&mut lapce, "file9.txt") > 200.0);
    crate::closing_tabs::click_close(&mut lapce, "file0.txt");
    lapce.settle();
    assert!(!has_node(&lapce.snapshot(), "Tab \"file0.txt\""));
    assert_eq!(left_of_tab(&mut lapce, "file1.txt"), left);
    assert!(out_of_the_strip(&mut lapce, "file9.txt") > 100.0);
}

fn the_tab_strip_stays_as_a_file_opens_at_a_place_in_view() {
    let mut lapce = open_ten_files(|_, _| ());
    with_first_tab(&mut lapce, |tab| {
        use floem::reactive::{SignalGet, SignalUpdate};
        let id = tab.main_split.active_editor_tab.get_untracked().unwrap();
        let tabs = tab.main_split.editor_tabs.get_untracked();
        tabs[&id].update(|tab| tab.active = 4);
    });
    lapce.settle();
    let left = left_of_tab(&mut lapce, "file4.txt");
    lapce.click_node("Label value=\"new.txt\"");
    lapce.settle();
    assert_eq!(out_of_the_strip(&mut lapce, "new.txt"), 0.0);
    assert_eq!(left_of_tab(&mut lapce, "file4.txt"), left);
}

fn the_tab_strip_follows_a_file_that_takes_a_previews_place() {
    let mut lapce = open_ten_files(|_, _| ());
    lapce.click_node("Label value=\"new.txt\"");
    lapce.settle();
    turn_wheel(&lapce, 450.0, 50.0, 0.0, 100.0);
    lapce.settle();
    assert!(out_of_the_strip(&mut lapce, "new.txt") > 100.0);
    lapce.click_node("Label value=\"other.txt\"");
    lapce.settle();
    assert_eq!(out_of_the_strip(&mut lapce, "other.txt"), 0.0);
}

fn the_tab_strip_is_at_the_front_tab_after_a_restart() {
    let mut lapce = restart(open_ten_files(|_, _| ()));
    lapce.wait_for("the tabs", |o| has_node(o, "Tab \"file9.txt\""));
    lapce.settle();
    assert_eq!(out_of_the_strip(&mut lapce, "file9.txt"), 0.0);
}

pub fn restart(lapce: Lapce) -> Lapce {
    let fixture = lapce.fixture.clone();
    drop(lapce);
    let mut lapce = Lapce::start(fixture);
    lapce.settle();
    lapce
}

fn a_file_moved_by_a_name_with_dots_is_the_same_one() {
    let mut lapce = Lapce::start(two_files().file("one/c.txt", "c\n"));
    lapce.settle();
    lapce.click_node("Label value=\"one\"");
    open_confirmed(&mut lapce, "c.txt");
    type_new_name(&mut lapce, "../two/./d.txt");
    let d = lapce.fixture.workspace().join("two").join("d.txt");
    lapce.wait_until("the file is moved", || d.exists());
    let path = read_first_tab(&lapce, |tab| {
        use floem::reactive::{SignalGet, SignalWith};
        let editor = tab.main_split.active_editor.get_untracked().unwrap();
        let content = editor.doc().content;
        content.with_untracked(|content| content.path().cloned())
    });
    assert_eq!(path.unwrap().as_os_str(), d.as_os_str());
    write_from_outside(&mut lapce, "two/d.txt", "theirs\n");
    type_and_save(&mut lapce, "two/d.txt", "x");
    let mut lapce = restart(lapce);
    assert_eq!(editors_on(&lapce, "two/d.txt")[0].text, "xtheirs\n");
    type_and_save(&mut lapce, "two/d.txt", "y");
}

/// The proxy has renamed the file, and the app does not know yet.
fn an_edit_on_its_way_as_the_file_is_renamed_is_not_lost() {
    let mut lapce = Lapce::start(two_files());
    open_confirmed(&mut lapce, "a.txt");
    let workspace = lapce.fixture.workspace().to_path_buf();
    with_first_tab(&mut lapce, move |tab| {
        use floem::reactive::SignalGet;
        use lapce_app::command::InternalCommand;
        use lapce_core::{
            cursor::CursorAffinity, editor::EditType, selection::Selection,
        };
        tab.common
            .internal_command
            .send(InternalCommand::FinishRenamePath {
                current_path: workspace.join("a.txt"),
                new_path: workspace.join("z.txt"),
            });
        let editor = tab.main_split.active_editor.get_untracked().unwrap();
        let start = Selection::caret(0, CursorAffinity::Backward);
        editor
            .doc()
            .do_raw_edit(&[(start, "typed ")], EditType::InsertChars);
    });
    assert_eq!(editors_on(&lapce, "z.txt")[0].text, "typed alpha\n");
    type_and_save(&mut lapce, "z.txt", "x");
}

fn a_diff_tab_of_a_renamed_file_goes_on() {
    let mut lapce = Lapce::start(repository(true));
    open_a_diff_editor(&mut lapce);
    rename(&mut lapce, "changed.txt", "z.txt");
    let shows = |o: &str| o.contains("z.txt") && o.contains("(Diff)");
    lapce.wait_for("the diff tab's new name", shows);
    let right = |lapce: &Lapce| {
        read_first_tab(lapce, |tab| {
            use floem::reactive::{SignalGet, SignalWith};
            let diffs = tab.main_split.diff_editors.get_untracked();
            let doc = diffs.values().next().expect("a diff").right.doc();
            doc.buffer.with_untracked(|b| b.to_string())
        })
    };
    assert_eq!(right(&lapce), "after\n");
    let path = lapce.fixture.workspace().join("z.txt");
    std::fs::write(path, "theirs\n").unwrap();
    lapce.wait_until_app("another program's text", |l| right(l) == "theirs\n");
    let mut lapce = restart(lapce);
    lapce.wait_for("the diff tab after a restart", shows);
    assert_eq!(right(&lapce), "theirs\n");
}

fn going_back_and_forward_leads_to_a_renamed_file() {
    back_and_forward_over_a_rename(false);
}

fn going_back_and_forward_in_a_tab_group_leads_to_a_renamed_file() {
    back_and_forward_over_a_rename(true);
}

fn back_and_forward_over_a_rename(in_the_group: bool) {
    let mut lapce = Lapce::start(two_files());
    let go = move |lapce: &mut Lapce, back: bool| {
        with_first_tab(lapce, move |tab| match back {
            true => tab.main_split.jump_location_backward(in_the_group),
            false => tab.main_split.jump_location_forward(in_the_group),
        });
    };
    open_confirmed(&mut lapce, "a.txt");
    open_confirmed(&mut lapce, "b.txt");
    rename(&mut lapce, "a.txt", "z.txt");
    let active = |lapce: &Lapce| {
        let count = |name: &str| editors_on(lapce, name).len();
        (active_editor_text(lapce), count("z.txt"), count("a.txt"))
    };
    go(&mut lapce, true);
    assert_eq!(active(&lapce), ("alpha\n".to_string(), 1, 0), "back");
    go(&mut lapce, false);
    assert_eq!(active(&lapce), ("beta\n".to_string(), 1, 0), "forward");
}

fn an_error_of_no_width_has_a_mark_and_is_listed() {
    use crate::language_server::{Script, error_at};
    let errors = vec![
        error_at(0, 4, "before a word"),
        error_at(0, 7, "at a line's end"),
        error_at(1, 0, "on an empty line"),
        error_at(3, 0, "at the text's end"),
    ];
    let fixture = Fixture::new().file("a.txt", "one two\n\nend\n");
    let fixture = fixture.settings("[editor]\nonly-render-error-styling = false\n");
    let fixture = fixture.language_server(Script::new().on_open(errors));
    let mut lapce = Lapce::start(fixture);
    open_confirmed(&mut lapce, "a.txt");
    lapce.click_panel_switcher("Problems");
    for message in [
        "before a word",
        "at a line's end",
        "on an empty line",
        "at the text's end",
    ] {
        lapce.wait_for(&format!("{message:?} in the list"), |o| {
            has_node(o, &format!("Label value=\"{message}\""))
        });
    }
    // Each line's underlined places, and the messages after its text.
    let marks = read_first_tab(&lapce, |tab| {
        use floem::reactive::SignalGet;
        let editor = tab.main_split.active_editor.get_untracked().unwrap();
        (0..4)
            .map(|line| {
                let layout = editor.editor.text_layout(line);
                let waves = layout.extra_style.iter().filter(|style| {
                    style.wave_line.is_some() && style.width.unwrap_or(0.0) > 0.0
                });
                let messages = layout.phantom_text.text.iter();
                let messages: Vec<_> =
                    messages.map(|t| t.text.trim().to_string()).collect();
                (waves.count(), messages)
            })
            .collect::<Vec<_>>()
    });
    let expected = [
        (2, vec!["before a word", "at a line's end"]),
        (0, vec!["on an empty line"]),
        (0, vec![]),
        (0, vec!["at the text's end"]),
    ];
    let expected = expected.map(|(waves, messages)| {
        let messages: Vec<_> = messages.into_iter().map(String::from).collect();
        (waves, messages)
    });
    assert_eq!(marks, expected);
}

/// The errors that the status line counts, and the messages in the problem panel's list.
fn counted_and_listed(lapce: &mut Lapce) -> (Option<String>, Vec<String>) {
    let outline = lapce.snapshot();
    let counted = status_counts(&outline).0.map(String::from);
    let rows = problem_rows(&outline);
    (counted, rows.into_iter().map(|row| row.2).collect())
}

fn error_over(from: (u32, u32), to: (u32, u32), message: &str) -> serde_json::Value {
    json!({
        "range": {
            "start": { "line": from.0, "character": from.1 },
            "end": { "line": to.0, "character": to.1 },
        },
        "severity": 1,
        "message": message,
    })
}

fn open_with_errors(
    text: &str,
    errors: Vec<serde_json::Value>,
    count: &str,
) -> Lapce {
    let script = crate::language_server::Script::new().on_open(errors);
    let fixture = Fixture::new()
        .file("a.txt", text)
        .settings("[editor]\nonly-render-error-styling = false\n");
    let mut lapce = Lapce::start(fixture.language_server(script));
    open_confirmed(&mut lapce, "a.txt");
    lapce.wait_for("the errors", |o| status_counts(o).0 == Some(count));
    lapce
}

fn next_error_goes_from_each_to_the_next() {
    let errors = vec![
        error_over((0, 4), (0, 4), "between"),
        error_over((0, 90), (0, 95), "past the line's end"),
        error_over((1, 0), (1, 0), "empty line"),
        error_over((70, 3), (80, 1), "past the text's end"),
    ];
    let mut lapce = open_with_errors("one two\n\nend\n", errors, "4");
    with_first_tab(&mut lapce, |tab| {
        use floem::reactive::{SignalGet, SignalUpdate};
        let editor = tab.main_split.active_editor.get_untracked().unwrap();
        editor.cursor().update(|c| {
            c.set_offset(
                0,
                lapce_core::cursor::CursorAffinity::Backward,
                false,
                false,
            )
        });
    });
    lapce.settle();
    let mut carets = Vec::new();
    for _ in 0..6 {
        lapce.run_command("Next Error");
        lapce.settle();
        carets.push(editors_on(&lapce, "a.txt")[0].caret);
    }
    assert_eq!(carets, [4, 7, 8, 13, 4, 7]);
}

fn previous_error_goes_from_each_to_the_one_before() {
    let errors = vec![
        error_over((0, 4), (0, 4), "between"),
        error_over((0, 90), (0, 95), "past the line's end"),
        error_over((1, 0), (1, 0), "empty line"),
        error_over((70, 3), (80, 1), "past the text's end"),
    ];
    let mut lapce = open_with_errors("one two\n\nend\n", errors, "4");
    with_first_tab(&mut lapce, |tab| {
        use floem::reactive::{SignalGet, SignalUpdate};
        use lapce_core::cursor::CursorAffinity;
        let editor = tab.main_split.active_editor.get_untracked().unwrap();
        editor
            .cursor()
            .update(|c| c.set_offset(0, CursorAffinity::Backward, false, false));
    });
    lapce.settle();
    let mut carets = Vec::new();
    for _ in 0..6 {
        lapce.run_command("Previous Error");
        lapce.settle();
        carets.push(editors_on(&lapce, "a.txt")[0].caret);
    }
    assert_eq!(carets, [13, 8, 7, 4, 13, 8]);
}

fn a_workspace_symbol_is_found_and_gone_to() {
    let mut lapce = heard_of_by_a_server("a\nb\nc\nd\n");
    lapce.run_command("Go To Symbol In Workspace");
    lapce.wait_for("the symbol", |o| o.contains("a_symbol"));
    lapce.press_key("Enter", &[]);
    lapce.settle();
    lapce.wait_until_app("the caret at the symbol", |lapce| {
        editors_on(lapce, "a.txt")[0].caret == 4
    });
}

/// Lapce with a.txt open and heard of by a language server.
fn heard_of_by_a_server(text: &str) -> Lapce {
    use crate::language_server::Script;
    let fixture = Fixture::new().file("a.txt", text);
    let mut lapce = Lapce::start(fixture.language_server(Script::new()));
    open_confirmed(&mut lapce, "a.txt");
    let fixture = lapce.fixture.clone();
    lapce.wait_until("the server has the file", || {
        let all = fixture.server_received();
        all.iter().any(|m| m["method"] == "textDocument/didOpen")
    });
    lapce
}

fn toggle_inlay_hints_writes_the_setting() {
    let mut fixture = Fixture::new().file("a.txt", "alpha\n");
    // Headless, Lapce reads its settings at the start alone.
    for on in [false, true] {
        let mut lapce = Lapce::start(fixture);
        editor_on_a_txt(&mut lapce);
        lapce.run_command("Toggle Inlay Hints");
        fixture = lapce.fixture.clone();
        let settings = fixture.profile().join("config/settings.toml");
        let settings = std::fs::read_to_string(settings).unwrap();
        let line = format!("enable-inlay-hints = {on}");
        assert!(settings.contains(&line), "{settings}");
    }
}

fn add_a_remote(folder: &std::path::Path) {
    let remote = "https://example.invalid/someone/project.git";
    for (key, value) in [
        ("remote.origin.url", remote),
        ("remote.origin.fetch", "+refs/heads/*:refs/remotes/origin/*"),
        ("branch.main.remote", "origin"),
        ("branch.main.merge", "refs/heads/main"),
    ] {
        git_in(folder, &["config", key, value]);
    }
}

fn the_remote_url_of_the_active_file_is_copied() {
    let fixture = Fixture::new()
        .file("dir/a.txt", "one\ntwo\nthree\nfour\n")
        .git("main", &[])
        .file("dir/b.txt", "not in git yet\n");
    let folder = fixture.workspace().to_path_buf();
    add_a_remote(&folder);
    let commit = git_in(&folder, &["rev-parse", "HEAD"]);
    let mut lapce = Lapce::start(fixture);
    lapce.settle();
    lapce.click_node("Label value=\"dir\"");
    lapce.settle();
    open_confirmed(&mut lapce, "a.txt");
    let shift: &[&str] = &["shift"];
    for (keys, lines) in [
        (&[("ArrowUp", &[][..]); 5][..], "L1"),
        (&[("ArrowDown", &[][..])], "L2"),
        (&[("ArrowRight", shift)], "L2"),
        (&[("ArrowDown", shift)], "L2-L3"),
        // Up to the start of line 4, with nothing of it.
        (&[("ArrowDown", shift), ("Home", shift)], "L2-L3"),
        (&[("ArrowRight", shift)], "L2-L4"),
        (&[("Home", &[]), ("ArrowUp", shift)], "L3"),
        (&[("ArrowUp", shift)], "L2-L3"),
    ] {
        for (key, held) in keys {
            lapce.press_key(key, held);
        }
        read_first_tab(&mut lapce, |_| {
            floem::Clipboard::set_contents("before".to_string()).unwrap()
        });
        lapce.run_command("Copy Remote File Url");
        let url = format!(
            "https://example.invalid/someone/project/blob/{}/dir/a.txt#{lines}",
            commit.trim()
        );
        let what = format!("{lines} in the clipboard after {keys:?}");
        lapce.wait_until_app(&what, move |lapce| {
            let copied = read_first_tab(lapce, |_| floem::Clipboard::get_contents());
            copied.is_ok_and(|copied| copied == url)
        });
    }
}

fn a_changed_file() -> Lapce {
    let fixture = Fixture::new()
        .file("a.txt", "alpha\n")
        .file("b.txt", "beta\n")
        .git("main", &[("a.txt", "changed\n"), ("b.txt", "changed\n")]);
    let mut lapce = Lapce::start(fixture);
    lapce.wait_for("the change mark", |o| {
        has_node(o, "Button \"Source Control\" value=\"main*\"")
    });
    open_confirmed(&mut lapce, "a.txt");
    lapce
}

const DISCARD: &str = "Label value=\"Discard Changes\"";

fn discard_file_changes_restores_the_active_file() {
    let mut lapce = a_changed_file();
    lapce.run_command("Discard File Changes");
    assert!(!has_node(&lapce.snapshot(), DISCARD), "nothing to ask");
    lapce.wait_until_app("a.txt as committed", |lapce| {
        active_editor_text(lapce) == "alpha\n"
    });
    assert_eq!(on_disk(&lapce, "a.txt").as_deref(), Some("alpha\n"));
    assert_eq!(on_disk(&lapce, "b.txt").as_deref(), Some("changed\n"));
}

fn discard_file_changes_asks_for_unsaved_text_first() {
    let mut lapce = a_changed_file();
    type_unsaved(&mut lapce, "NEW ");
    lapce.run_command("Discard File Changes");
    lapce.wait_for("the question", |o| has_node(o, DISCARD));
    assert_eq!(on_disk(&lapce, "a.txt").as_deref(), Some("changed\n"));
    lapce.click_node("Label value=\"Cancel\"");
    lapce.settle();
    assert_eq!(active_editor_text(&lapce), "NEW changed\n");
    assert_eq!(on_disk(&lapce, "a.txt").as_deref(), Some("changed\n"));

    lapce.run_command("Discard File Changes");
    lapce.click_node(DISCARD);
    lapce.wait_until_app("a.txt as committed", |lapce| {
        active_editor_text(lapce) == "alpha\n"
    });
    assert_eq!(on_disk(&lapce, "a.txt").as_deref(), Some("alpha\n"));
    assert!(!editors_on(&lapce, "a.txt")[0].changed);
    lapce.focus_editor();
    lapce.press_command_key("z", &[]);
    lapce.settle();
    assert_eq!(active_editor_text(&lapce), "NEW changed\n");
}

fn the_old_text_of_a_diff_is_of_the_active_file_too() {
    let fixture = Fixture::new()
        .file("dir/old.txt", "one\ntwo\nthree\n")
        .git("main", &[]);
    let folder = fixture.workspace().to_path_buf();
    add_a_remote(&folder);
    git_in(&folder, &["mv", "dir/old.txt", "changed.txt"]);
    let commit = git_in(&folder, &["rev-parse", "HEAD"]);
    let mut lapce = Lapce::start(fixture);
    open_a_diff_editor(&mut lapce);
    with_first_tab(&mut lapce, |tab| {
        use floem::reactive::{SignalGet, SignalUpdate, SignalWith};
        use lapce_core::cursor::CursorAffinity;
        let diffs = tab.main_split.diff_editors.get_untracked();
        let diff = diffs.values().next().expect("a diff editor");
        diff.focus_right.set(false);
        diff.left.cursor().update(|cursor| {
            let second = "one\n".len();
            cursor.set_offset(second, CursorAffinity::Backward, false, false)
        });
        assert!(
            diff.left
                .doc()
                .content
                .with_untracked(|c| c.path().is_none())
        );
    });
    // The last commit has the file by its old name alone.
    lapce.run_command("Copy Remote File Url");
    let url = format!(
        "https://example.invalid/someone/project/blob/{}/dir/old.txt#L2",
        commit.trim()
    );
    lapce.wait_until_app("the url in the clipboard", move |lapce| {
        let copied = read_first_tab(lapce, |_| floem::Clipboard::get_contents());
        copied.is_ok_and(|copied| copied == url)
    });

    std::fs::write(folder.join("changed.txt"), "one\ntwo\nfour\n").unwrap();
    git_in(&folder, &["add", "."]);
    git_in(
        &folder,
        &[
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.invalid",
            "commit",
            "-qm",
            "Rename",
        ],
    );
    std::fs::write(folder.join("changed.txt"), "one\ntwo\nfive\n").unwrap();
    lapce.wait_until_app("a change of the file by its new name", |lapce| {
        read_first_tab(lapce, |tab| {
            use floem::reactive::SignalWith;
            use lapce_rpc::source_control::FileDiffKind::Modified;
            tab.source_control
                .file_diffs
                .with_untracked(|d| d.values().any(|(d, _)| d.kind() == Modified))
        })
    });
    lapce.run_command("Discard File Changes");
    let file = folder.join("changed.txt");
    lapce.wait_until_app("the file as committed", move |_| {
        std::fs::read_to_string(&file).is_ok_and(|text| text == "one\ntwo\nfour\n")
    });
}

#[cfg(target_os = "linux")]
fn discard_file_changes_of_a_new_name_keeps_its_unsaved_text_in_the_tab() {
    let trashed = trashed_by("inner_discards_an_active_new_file");
    assert_eq!(trashed, ["new\n"]);
    let trashed = trashed_by("inner_discards_an_active_renamed_file");
    assert_eq!(trashed, ["text\n"]);
}

#[cfg(target_os = "linux")]
fn inner_discards_an_active_new_file() {
    let fixture = Fixture::new()
        .file("kept.txt", "kept\n")
        .git("main", &[("new.txt", "new\n")]);
    discard_the_active_new_txt(fixture, "NEW new\n");
}

#[cfg(target_os = "linux")]
fn inner_discards_an_active_renamed_file() {
    let lapce = discard_the_active_new_txt(renamed_file(), "NEW text\n");
    assert_eq!(on_disk(&lapce, "dir/old.txt").as_deref(), Some("text\n"));
}

#[cfg(target_os = "linux")]
fn discard_the_active_new_txt(fixture: Fixture, unsaved: &str) -> Lapce {
    let mut lapce = Lapce::start(fixture);
    lapce.wait_for("the change mark", |o| {
        has_node(o, "Button \"Source Control\" value=\"main*\"")
    });
    open_confirmed(&mut lapce, "new.txt");
    type_unsaved(&mut lapce, "NEW ");
    lapce.run_command("Discard File Changes");
    lapce.wait_for("no change mark", |o| {
        assert!(!has_node(o, DISCARD), "nothing to ask");
        has_node(o, "Button \"Source Control\" value=\"main\"")
    });
    assert_eq!(on_disk(&lapce, "new.txt"), None);
    assert_eq!(active_editor_text(&lapce), unsaved);
    lapce
}

fn discard_file_changes_tells_of_a_file_without_a_change() {
    let mut lapce =
        Lapce::start(Fixture::new().file("a.txt", "alpha\n").git("main", &[]));
    open_confirmed(&mut lapce, "a.txt");
    lapce.run_command("Discard File Changes");
    lapce.wait_for("the message", |o| o.contains("a.txt has no changes"));
}

fn next_error_goes_by_the_place_after_an_edit() {
    let errors = vec![
        error_over((3, 0), (3, 1), "first"),
        error_over((4, 0), (4, 1), "second"),
    ];
    let mut lapce = open_with_errors("a\nb\nc\nd\ne\nf\n", errors, "2");
    // The first three lines go, and the server has said nothing yet.
    with_first_tab(&mut lapce, |tab| {
        use floem::reactive::SignalGet;
        use lapce_core::{editor::EditType, selection::Selection};
        let editor = tab.main_split.active_editor.get_untracked().unwrap();
        editor.doc().do_raw_edit(
            &[(
                Selection::region(
                    0,
                    6,
                    lapce_core::cursor::CursorAffinity::Backward,
                ),
                "",
            )],
            EditType::Delete,
        );
    });
    lapce.settle();
    assert_eq!(active_editor_text(&lapce), "d\ne\nf\n");
    with_first_tab(&mut lapce, |tab| {
        use floem::reactive::{SignalGet, SignalUpdate};
        let editor = tab.main_split.active_editor.get_untracked().unwrap();
        editor.cursor().update(|c| {
            c.set_offset(
                0,
                lapce_core::cursor::CursorAffinity::Backward,
                false,
                false,
            )
        });
    });
    lapce.settle();
    let mut carets = Vec::new();
    for _ in 0..4 {
        lapce.run_command("Next Error");
        lapce.settle();
        carets.push(editors_on(&lapce, "a.txt")[0].caret);
    }
    assert_eq!(carets, [2, 0, 2, 0]);
}

/// For each line: the widths of its waves, whether it has a coloured background, and its messages.
fn marks_of_lines(
    lapce: &Lapce,
    lines: usize,
) -> Vec<(Vec<f64>, bool, Vec<String>)> {
    read_first_tab(lapce, move |tab| {
        use floem::reactive::SignalGet;
        let editor = tab.main_split.active_editor.get_untracked().unwrap();
        (0..lines)
            .map(|line| {
                let layout = editor.editor.text_layout(line);
                let waves =
                    layout.extra_style.iter().filter(|s| s.wave_line.is_some());
                let waves = waves.map(|s| s.width.unwrap_or(-1.0).round()).collect();
                let back = layout.extra_style.iter().any(|s| s.bg_color.is_some());
                let texts = layout
                    .phantom_text
                    .text
                    .iter()
                    .map(|t| t.text.trim().to_string())
                    .collect();
                (waves, back, texts)
            })
            .collect()
    })
}

/// The place of each error, by its message, in the order of the list.
fn places_of_errors(lapce: &Lapce) -> Vec<(String, (usize, usize))> {
    read_first_tab(lapce, |tab| {
        use floem::reactive::{SignalGet, SignalWith};
        let editor = tab.main_split.active_editor.get_untracked().unwrap();
        editor.doc().diagnostics.diagnostics.with_untracked(|all| {
            all.iter()
                .map(|d| (d.diagnostic.message.clone(), d.range.unwrap()))
                .collect()
        })
    })
}

fn each_error_has_its_place_and_its_line() {
    let errors = vec![
        error_over((0, 2), (0, 3), "narrow"),
        error_over((0, 6), (0, 1), "reversed"),
        error_over((1, 0), (2, 0), "up to the next line"),
        error_over((2, 3), (2, 3), "expected more"),
    ];
    let mut lapce = open_with_errors("one two\nend\nabc\nlast\n", errors, "4");
    let place = |message: &str, start, end| (message.to_string(), (start, end));
    let expected = [
        place("reversed", 1, 6),
        place("narrow", 2, 3),
        place("up to the next line", 8, 12),
        place("expected more", 15, 15),
    ];
    assert_eq!(places_of_errors(&lapce), expected);
    let messages = |lapce: &Lapce| {
        marks_of_lines(lapce, 5)
            .into_iter()
            .map(|line| line.2)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        messages(&lapce),
        [
            vec!["reversed", "narrow"],
            vec!["up to the next line"],
            vec!["expected more"],
            vec![],
            vec![]
        ]
    );
    // What is typed at the start of an error is not of it, and an error of no width goes along
    // with a line that is begun at its place.
    let edit = |lapce: &mut Lapce, at: usize, text: &'static str| {
        with_first_tab(lapce, move |tab| {
            use floem::reactive::SignalGet;
            use lapce_core::{
                cursor::CursorAffinity, editor::EditType, selection::Selection,
            };
            let editor = tab.main_split.active_editor.get_untracked().unwrap();
            editor.doc().do_raw_edit(
                &[(Selection::caret(at, CursorAffinity::Backward), text)],
                EditType::InsertChars,
            );
        });
        lapce.settle();
    };
    edit(&mut lapce, 15, "\n");
    assert_eq!(places_of_errors(&lapce)[3], place("expected more", 16, 16));
    assert_eq!(
        messages(&lapce)[2..4],
        [vec![], vec!["expected more".to_string()]]
    );
    edit(&mut lapce, 8, "xy");
    assert_eq!(
        places_of_errors(&lapce)[2],
        place("up to the next line", 10, 14)
    );
}

fn a_new_message_at_the_same_place_is_shown() {
    let script = crate::language_server::Script::new()
        .on_open(vec![error_over((0, 0), (0, 3), "the old one")])
        .on_change(vec![error_over((0, 0), (0, 3), "the new one")]);
    let mut lapce = Lapce::start(
        Fixture::new()
            .file("a.txt", "one\n")
            .language_server(script),
    );
    open_confirmed(&mut lapce, "a.txt");
    lapce.click_panel_switcher("Problems");
    lapce.wait_for("the old one", |o| {
        has_node(o, "ListBoxOption \"the old one\"")
    });
    with_first_tab(&mut lapce, |tab| {
        use floem::reactive::SignalGet;
        use lapce_core::{
            cursor::CursorAffinity, editor::EditType, selection::Selection,
        };
        let editor = tab.main_split.active_editor.get_untracked().unwrap();
        editor.doc().do_raw_edit(
            &[(Selection::caret(4, CursorAffinity::Backward), "x")],
            EditType::InsertChars,
        );
    });
    lapce.wait_for_within(Duration::from_secs(5), "the new one", |o| {
        has_node(o, "ListBoxOption \"the new one\"")
    });
}

fn every_counted_error_is_listed(text: &str) {
    use crate::language_server::Script;
    let error = error_over;
    let errors = vec![
        error((0, 1), (0, 1), "same"),
        error((0, 1), (0, 1), "same"),
        error((0, 1), (0, 1), "same place"),
        error((0, 4), (0, 1), "reversed"),
        error((0, 2), (2, 1), "over lines"),
        error((1, 0), (2, 0), "up to a line's start"),
        error((0, 90), (0, 95), "past the line's end"),
        error((70, 3), (80, 1), "past the text's end"),
    ];
    let mut messages: Vec<_> = errors
        .iter()
        .map(|e| e["message"].as_str().unwrap().to_string())
        .collect();
    messages.sort();
    let expected = (Some("8".to_string()), messages);
    let fixture = Fixture::new().file("a.txt", text);
    let script = Script::new().on_open(errors.clone());
    let mut lapce = Lapce::start(fixture.language_server(script));
    open_confirmed(&mut lapce, "a.txt");
    lapce.click_panel_switcher("Problems");
    lapce.wait_for("the errors", |o| status_counts(o).0 == Some("8"));
    assert_eq!(counted_and_listed(&mut lapce), expected, "of {text:?}");
    // The server says nothing of the change, so all stay.
    type_unsaved(&mut lapce, "new ");
    assert_eq!(counted_and_listed(&mut lapce), expected, "after a change");
    lapce.press_command_key("a", &[]);
    lapce.press_key("Backspace", &[]);
    lapce.settle();
    assert_eq!(active_editor_text(&lapce), "");
    assert_eq!(counted_and_listed(&mut lapce), expected, "with no text");
}

fn every_counted_error_of_a_file_is_listed() {
    every_counted_error_is_listed("alpha\nbeta\ngamma\n");
}

fn every_counted_error_of_an_unended_line_is_listed() {
    every_counted_error_is_listed("no line ending");
}

fn every_counted_error_of_an_empty_file_is_listed() {
    every_counted_error_is_listed("");
}

/// Not that of the character which is underlined for it.
fn an_error_of_no_width_leads_to_its_own_place() {
    use crate::language_server::{Script, error_at};
    let script = Script::new().on_open(vec![error_at(0, 5, "expected more")]);
    let fixture = two_files().language_server(script);
    let mut lapce = Lapce::start(fixture);
    open_confirmed(&mut lapce, "a.txt");
    lapce.click_panel_switcher("Problems");
    lapce.wait_for("the error", |o| status_counts(o).0 == Some("1"));
    lapce.click_node("ListBoxOption \"expected more\"");
    lapce.settle();
    assert_eq!(editors_on(&lapce, "a.txt")[0].caret, 5);
    with_first_tab(&mut lapce, |tab| {
        use floem::reactive::SignalGet;
        let editor = tab.main_split.active_editor.get_untracked().unwrap();
        editor.get_code_actions();
    });
    let fixture = lapce.fixture.clone();
    lapce.wait_until("the server is asked how to mend it", move || {
        fixture.server_received().iter().any(|m| {
            m["method"] == "textDocument/codeAction"
                && m["params"]["range"]["start"]["character"] == 5
                && m["params"]["context"]["diagnostics"][0]["message"]
                    == "expected more"
        })
    });
}

fn a_renamed_files_problems_are_those_of_its_new_name() {
    use crate::language_server::{Script, diagnostic};
    let script = Script::new().on_open(vec![diagnostic(0, 5, 1, "an error")]);
    let mut lapce = Lapce::start(two_files().language_server(script));
    open_confirmed(&mut lapce, "a.txt");
    let problems = |lapce: &Lapce| {
        read_first_tab(lapce, |tab| {
            use floem::reactive::{SignalGet, SignalWith};
            let mut found: Vec<_> =
                tab.main_split.diagnostics.with_untracked(|all| {
                    all.iter()
                        .map(|(path, d)| {
                            let name = path.file_name().unwrap().to_string_lossy();
                            (name.to_string(), d.diagnostics.get_untracked().len())
                        })
                        .filter(|(_, count)| *count > 0)
                        .collect()
                });
            found.sort();
            let editor = tab.main_split.active_editor.get_untracked().unwrap();
            let shown = editor.doc().diagnostics.diagnostics;
            let shown = shown.with_untracked(|all| {
                all.iter().filter(|d| d.range.is_some()).count()
            });
            (found, shown)
        })
    };
    let of = |name: &str| (vec![(name.to_string(), 1)], 1);
    lapce.wait_until_app("a.txt's problem", |l| problems(l) == of("a.txt"));
    rename(&mut lapce, "a.txt", "z.txt");
    lapce.wait_until_app("z.txt's problem alone", |l| problems(l) == of("z.txt"));
}

fn a_breakpoint_moves_with_its_file() {
    use lapce_app::debug::LapceBreakpoint;
    let mut lapce = Lapce::start(two_files());
    open_confirmed(&mut lapce, "a.txt");
    let a = lapce.fixture.workspace().join("a.txt");
    with_first_tab(&mut lapce, move |tab| {
        use floem::reactive::SignalUpdate;
        let breakpoint = LapceBreakpoint {
            id: None,
            verified: false,
            message: None,
            line: 0,
            offset: 0,
            dap_line: None,
            active: true,
        };
        tab.common.breakpoints.update(|all| {
            all.insert(a, [(0, breakpoint)].into());
        });
    });
    rename(&mut lapce, "a.txt", "z.txt");
    let z = lapce.fixture.workspace().join("z.txt");
    let breakpoints = |lapce: &Lapce| {
        read_first_tab(lapce, |tab| {
            use floem::reactive::SignalWith;
            let all = |all: &std::collections::BTreeMap<_, _>| {
                all.keys().cloned().collect::<Vec<std::path::PathBuf>>()
            };
            tab.common.breakpoints.with_untracked(all)
        })
    };
    assert_eq!(breakpoints(&lapce), std::slice::from_ref(&z));
    let lapce = restart(lapce);
    assert_eq!(breakpoints(&lapce), [z], "after a restart");
}

/// The lines of a.txt with a breakpoint, after each of `lines` is given one and `edits` are made.
fn breakpoints_after(
    text: &str,
    lines: &[usize],
    edits: &'static [(usize, usize, &str)],
) -> Vec<String> {
    use floem::reactive::{SignalUpdate, SignalWith};
    use lapce_app::debug::LapceBreakpoint;
    use lapce_core::{
        buffer::rope_text::RopeText, cursor::CursorAffinity, editor::EditType,
        selection::Selection,
    };
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", text));
    open_confirmed(&mut lapce, "a.txt");
    let path = lapce.fixture.workspace().join("a.txt");
    let breakpoints = lines.iter().map(|&line| {
        let breakpoint = LapceBreakpoint {
            id: None,
            verified: false,
            message: None,
            line,
            offset: 0,
            dap_line: None,
            active: true,
        };
        (line, breakpoint)
    });
    let (of, breakpoints) = (path.clone(), breakpoints.collect());
    with_first_tab(&mut lapce, move |tab| {
        tab.common.breakpoints.update(|all| {
            all.insert(of, breakpoints);
        });
    });
    lapce.with_app(move |app| {
        let doc = a_txt_editors(app)[0].doc();
        for (start, end, text) in edits {
            let place = Selection::region(*start, *end, CursorAffinity::Backward);
            doc.do_raw_edit(&[(place, text)], EditType::InsertChars);
        }
    });
    lapce.settle();
    lapce.with_app(move |app| {
        let doc = a_txt_editors(app)[0].doc();
        let all = doc.common.breakpoints;
        all.with_untracked(|all| {
            doc.buffer.with_untracked(|buffer| {
                let of = all[&path].iter();
                of.map(|(line, breakpoint)| {
                    assert_eq!(*line, breakpoint.line);
                    assert_eq!(buffer.offset_of_line(*line), breakpoint.offset);
                    buffer.line_content(*line).trim_end().to_string()
                })
                .collect()
            })
        })
    })
}

fn a_breakpoint_stays_on_its_line_when_lines_come_in_above_it() {
    let edits = &[(2, 2, "new\nother\n"), (14, 14, "1\n2"), (0, 0, "\n")];
    assert_eq!(
        breakpoints_after("a\nb\nc\nd\n", &[0, 1, 2], edits),
        ["a", "b", "2c"]
    );
}

fn a_breakpoint_stays_on_a_line_that_is_written_anew() {
    // The line with its break, its first word, and a letter at its start.
    let edits = &[(2, 4, "B\n"), (4, 5, "C"), (6, 6, "x")];
    assert_eq!(
        breakpoints_after("a\nb\nc\nd\n", &[1, 2, 3], edits),
        ["B", "C", "xd"]
    );
}

fn a_breakpoint_stays_on_its_line_in_a_text_replaced_whole() {
    let whole = &[(0, 8, "a\nnew\nb\n  c\nD\n")];
    assert_eq!(
        breakpoints_after("a\nb\nc\nd\n", &[0, 1, 2, 3], whole),
        ["a", "b", "  c", "D"]
    );
}

fn a_new_extension_gives_a_file_another_language() {
    use crate::language_server::Script;
    let fixture = Fixture::new().file("x.txt", "fn main() {}\n");
    let mut lapce = Lapce::start(fixture.language_server(Script::new()));
    open_confirmed(&mut lapce, "x.txt");
    let uri = |name: &str| {
        let path = lapce.fixture.workspace().join(name);
        url::Url::from_file_path(path).unwrap().to_string()
    };
    let (txt, rs) = (uri("x.txt"), uri("x.rs"));
    let language = |lapce: &Lapce| {
        read_first_tab(lapce, |tab| {
            use floem::reactive::{SignalGet, SignalWith};
            let editor = tab.main_split.active_editor.get_untracked().unwrap();
            editor.doc().syntax.with_untracked(|s| s.language)
        })
    };
    use lapce_core::language::LapceLanguage;
    // The server is one for plain text.
    let fixture = lapce.fixture.clone();
    let sent = move || -> Vec<(String, String)> {
        let of = |m: &serde_json::Value| {
            let method = m["method"].as_str()?.strip_prefix("textDocument/did")?;
            let uri = m["params"]["textDocument"]["uri"].as_str()?;
            Some((method.to_string(), uri.to_string()))
        };
        fixture.server_received().iter().filter_map(of).collect()
    };
    let opened = |uri: &String| ("Open".to_string(), uri.clone());
    let closed = ("Close".to_string(), txt.clone());
    lapce.wait_until("x.txt opened", || sent() == [opened(&txt)]);
    rename(&mut lapce, "x.txt", "x.rs");
    assert_eq!(language(&lapce), LapceLanguage::Rust);
    let told = [opened(&txt), closed.clone()];
    lapce.wait_until("x.txt closed", || sent() == told);
    type_and_save(&mut lapce, "x.rs", "// ");
    assert_eq!(sent(), told, "nothing of {rs}");
    rename(&mut lapce, "x.rs", "x.txt");
    assert_eq!(language(&lapce), LapceLanguage::PlainText);
    let told = [opened(&txt), closed, opened(&txt)];
    lapce.wait_until("x.txt opened again", || sent() == told);
}

fn an_untitled_file_is_not_saved_onto_an_open_one() {
    let mut lapce = Lapce::start(two_files());
    open_confirmed(&mut lapce, "a.txt");
    open_an_untitled_file(&mut lapce);
    type_unsaved(&mut lapce, "NEW");
    save_untitled_as(&mut lapce, "a.txt");
    assert_eq!(on_disk(&lapce, "a.txt").as_deref(), Some("alpha\n"));
    let messages = messages(&lapce);
    assert!(messages[0].contains("is open in a tab"), "{messages:?}");
    assert_eq!(active_editor_text(&lapce), "NEW");
    assert_eq!(editors_on(&lapce, "a.txt").len(), 1);
}

fn an_untitled_file_that_cannot_be_saved_stays_untitled() {
    let mut lapce = Lapce::start(two_files());
    open_an_untitled_file(&mut lapce);
    type_unsaved(&mut lapce, "NEW");
    let z = lapce.fixture.workspace().join("z.txt");
    std::fs::create_dir(&z).unwrap();
    save_untitled_as(&mut lapce, "z.txt");
    let messages = messages(&lapce);
    assert!(messages[0].contains("Can't save"), "{messages:?}");
    std::fs::remove_dir(&z).unwrap();
    save_untitled_as(&mut lapce, "z.txt");
    wait_saved(&mut lapce, "z.txt", "NEW");
    let lapce = restart(lapce);
    assert_eq!(editors_on(&lapce, "z.txt")[0].text, "NEW");
}

fn a_moved_file_keeps_its_unsaved_text() {
    let mut lapce = Lapce::start(two_files().file("one/c.txt", "c\n"));
    lapce.settle();
    lapce.click_node("Label value=\"one\"");
    open_confirmed(&mut lapce, "c.txt");
    type_unsaved(&mut lapce, "NEW ");
    let before = editors_on(&lapce, "one/c.txt");
    type_new_name(&mut lapce, "../two/./d.txt");
    let d = lapce.fixture.workspace().join("two/d.txt");
    lapce.wait_until("the file is moved", || d.exists());
    keeps_its_unsaved_text(lapce, "two/d.txt", before);
}

#[cfg(unix)]
fn a_file_renamed_in_a_linked_workspace_keeps_its_unsaved_text() {
    let fixture = two_files();
    let linked = fixture.workspace().to_path_buf();
    let real = fixture.profile().join("workspace");
    std::fs::rename(&linked, &real).unwrap();
    std::os::unix::fs::symlink(&real, &linked).unwrap();
    let mut lapce = Lapce::start(fixture);
    open_confirmed(&mut lapce, "a.txt");
    type_unsaved(&mut lapce, "NEW ");
    let before = editors_on(&lapce, "a.txt");
    rename(&mut lapce, "a.txt", "z.txt");
    keeps_its_unsaved_text(lapce, "z.txt", before);
}

/// The file `name`, which has just got that name, has the editors it had `before`, also after
/// another program has written it and over a restart, and its text is then saved.
fn keeps_its_unsaved_text(mut lapce: Lapce, name: &str, before: Vec<OpenEditor>) {
    assert!(before[0].changed);
    assert_eq!(editors_on(&lapce, name), before, "once renamed");
    let path = lapce.fixture.workspace().join(name);
    std::fs::write(&path, "theirs\n").unwrap();
    lapce.never(Duration::from_secs(1), "", || false);
    assert_eq!(
        editors_on(&lapce, name),
        before,
        "written by another program"
    );
    let mut lapce = restart(lapce);
    assert_eq!(editors_on(&lapce, name), before, "after a restart");
    type_unsaved(&mut lapce, "x");
    let text = active_editor_text(&lapce);
    let file = name.rsplit('/').next().unwrap();
    save_and_answer(&mut lapce, file, "Overwrite");
    wait_saved(&mut lapce, name, &text);
}

fn each_split_of_a_file_keeps_its_caret_over_a_restart() {
    two_carets_over_a_restart(false);
}

/// The file's own text is there first, and the unsaved text then takes its place.
fn each_split_of_unsaved_text_keeps_its_caret_over_a_restart() {
    two_carets_over_a_restart(true);
}

fn two_carets_over_a_restart(unsaved: bool) {
    let fixture = Fixture::new().file("a.txt", "alpha\nbeta\n");
    let mut lapce = Lapce::start(fixture.clone());
    open_confirmed(&mut lapce, "a.txt");
    lapce.run_command("Split Vertical");
    if unsaved {
        select_in_a_txt(&mut lapce, 0, &[(0, 0)]);
        select_in_a_txt(&mut lapce, 1, &[(0, 0)]);
        lapce.focus_editor();
        lapce.type_text("one two ");
        lapce.settle();
    }
    select_in_a_txt(&mut lapce, 0, &[(2, 2)]);
    select_in_a_txt(&mut lapce, 1, &[(7, 7)]);
    // The order of the restored editors is not that of the first ones.
    let carets = |lapce: &Lapce| {
        let mut carets = a_txt_carets(lapce);
        carets.sort();
        carets
    };
    let before = carets(&lapce);
    assert_eq!((&before[0].1, &before[1].1), (&vec![(2, 2)], &vec![(7, 7)]));
    lapce.close_the_last_window_by_request();
    drop(lapce);
    let mut lapce = Lapce::start(fixture);
    lapce.settle();
    assert_eq!(carets(&lapce), before);
}

/// A session can have a split with one group in it, inside another. The group's end leaves the split
/// around it with one group, which goes up in its place.
fn a_group_that_moves_up_two_splits_can_still_be_resized() {
    use floem::reactive::{SignalGet, SignalUpdate, SignalWith};
    use lapce_app::main_split::{MainSplitData, SplitContent};

    let fixture = two_files();
    let mut lapce = Lapce::start(fixture.clone());
    open_confirmed(&mut lapce, "a.txt");
    lapce.run_command("Split Vertical");
    lapce.close_the_last_window_by_request();
    drop(lapce);

    let sessions = std::fs::read_dir(find_folder(fixture.profile(), "workspaces"));
    let sessions = sessions.unwrap().map(|entry| entry.unwrap().path());
    let session = sessions
        .map(|folder| folder.join("workspace_info"))
        .find(|file| file.exists())
        .expect("a session is saved");
    let text = std::fs::read_to_string(&session).unwrap();
    let mut info: serde_json::Value = serde_json::from_str(&text).unwrap();
    let group = info["split"]["children"][0].clone();
    let split = |direction: &str, children: &[&serde_json::Value]| serde_json::json!({ "Split": { "direction": direction, "children": children } });
    let inner = split("Vertical", &[&group]);
    let outer = split("Horizontal", &[&inner, &group]);
    info["split"]["children"] = serde_json::json!([outer, group]);
    std::fs::write(&session, info.to_string()).unwrap();

    let mut lapce = Lapce::start(fixture);
    lapce.settle();
    let root = |split: &MainSplitData| {
        let splits = split.splits.get_untracked();
        splits[&split.root_split].get_untracked().children
    };
    read_first_tab(&lapce, move |tab| {
        let main_split = &tab.main_split;
        let splits = main_split.splits.get_untracked();
        let first = |content: SplitContent| match content {
            SplitContent::Split(id) => splits[&id].get_untracked().children[0].1,
            SplitContent::EditorTab(_) => panic!("a split"),
        };
        match first(first(root(main_split)[0].1)) {
            SplitContent::EditorTab(id) => {
                main_split.active_editor_tab.set(Some(id));
            }
            SplitContent::Split(_) => panic!("a group"),
        };
    });
    lapce.settle();
    lapce.run_command("Split Close");
    lapce.settle();
    let widths = |lapce: &Lapce| {
        read_first_tab(lapce, move |tab| {
            let groups = tab.main_split.editor_tabs.get_untracked();
            let width = |(_, content): (_, SplitContent)| match content {
                SplitContent::EditorTab(id) => {
                    groups[&id].with_untracked(|group| group.layout_rect.width())
                }
                SplitContent::Split(_) => panic!("only groups are left"),
            };
            root(&tab.main_split)
                .into_iter()
                .map(width)
                .collect::<Vec<_>>()
        })
    };
    let before = widths(&lapce);
    assert_eq!(before.len(), 2);
    assert!((before[0] - before[1]).abs() < 2.0, "{before:?}");
    read_first_tab(&lapce, move |tab| {
        for ((size, _), to) in root(&tab.main_split).iter().zip([0.75, 0.25]) {
            size.set(to);
        }
    });
    lapce.settle();
    let after = widths(&lapce);
    assert!(after[0] > 2.5 * after[1], "{before:?}, then {after:?}");
}

fn find_folder(under: &std::path::Path, name: &str) -> std::path::PathBuf {
    let mut folders = vec![under.to_path_buf()];
    while let Some(folder) = folders.pop() {
        if folder.file_name().is_some_and(|it| it == name) {
            return folder;
        }
        let entries = std::fs::read_dir(&folder).unwrap();
        let paths = entries.map(|entry| entry.unwrap().path());
        folders.extend(paths.filter(|path| path.is_dir()));
    }
    panic!("no folder {name} under {under:?}");
}

/// Opens the theme's colours, whose view leaves editors behind that have ended, and closes them.
fn open_and_close_theme_colors(lapce: &mut Lapce) {
    lapce.run_command("Open Theme Color Settings");
    with_first_tab(lapce, |tab| {
        tab.main_split.editor_tab_child_close_active();
    });
    lapce.settle();
}

/// The key of this system, and one for insert mode, as Ctrl+W is off macOS.
fn the_keys_that_close_a_file_close_tabs_without_an_editor() {
    let keymaps = "[[keymaps]]\nkey = \"ctrl+alt+j\"\ncommand = \"split_close\"\nmode = \"i\"\n";
    let fixture = Fixture::new().file("a.txt", "alpha\n").keymaps(keymaps);
    let mut lapce = Lapce::start(fixture);
    for (command, tab) in [
        ("Open Settings", "Tab \"Settings\""),
        ("Open Theme Color Settings", "Tab \"Theme Colors\""),
        ("Open Keyboard Shortcuts", "Tab \"Keyboard Shortcuts\""),
    ] {
        for by_insert_key in [false, true] {
            lapce.run_command(command);
            lapce.settle();
            assert!(has_node(&lapce.snapshot(), tab), "{command}");
            if by_insert_key {
                lapce.press_key("j", &["ctrl", "alt"]);
            } else {
                lapce.press_command_key("w", &[]);
            }
            lapce.settle();
            let outline = lapce.snapshot();
            assert!(
                !has_node(&outline, tab),
                "{tab}, insert key {by_insert_key}"
            );
        }
    }
}

fn typing_goes_on_after_the_theme_color_settings_are_closed() {
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    open_confirmed(&mut lapce, "a.txt");
    open_and_close_theme_colors(&mut lapce);
    lapce.focus_editor();
    lapce.type_text("x");
    lapce.settle();
    assert_eq!(lapce.document_text("a.txt").as_deref(), Some("alpha\nx"));
}

/// The letters come without a rest, so that a parse runs at each.
fn the_colours_keep_up_with_typing() {
    use floem::{
        reactive::{SignalGet, SignalWith},
        views::editor::text::Styling,
    };
    use lapce_core::{
        buffer::rope_text::RopeText,
        language::LapceLanguage,
        syntax::{Syntax, SyntaxLayers, highlight::HighlightConfiguration},
    };
    const MANY: usize = 4000;
    let text = format!("[\n{}[\n[\n5,\n\n6]]]", "\"\u{5b57}b\", 23,\n".repeat(MANY));
    let mut lapce = Lapce::start(Fixture::new().file("a.json", &text));
    open_confirmed(&mut lapce, "a.json");
    lapce.focus_editor();
    let json = || {
        let query = "(string) @string (number) @constant";
        let language = tree_sitter_json::language();
        let config = HighlightConfiguration::new(language, query, "", "");
        let mut syntax = Syntax::from_language(LapceLanguage::Json);
        syntax.layers = Some(SyntaxLayers::new_empty(config.unwrap().into()));
        syntax
    };
    let doc = |lapce: &lapce_app::test_support::HeadlessLapce| {
        let editor = first_tab(lapce).main_split.active_editor.get_untracked();
        editor.unwrap().doc()
    };
    lapce.with_headless(move |lapce| {
        let doc = doc(lapce);
        doc.set_syntax(json());
        doc.parse_anew();
    });
    // A settle knows nothing of a parse that runs.
    let is_parsed = move |lapce: &Lapce| {
        lapce.with_headless(move |lapce| {
            let doc = doc(lapce);
            doc.syntax().with_untracked(|syntax| {
                syntax.styles.is_some() && syntax.rev == doc.rev()
            })
        })
    };
    lapce.wait_until_app("the first parse", is_parsed);
    let typed_in = lapce.with_headless(|lapce| {
        let editor = first_tab(lapce).main_split.active_editor.get_untracked();
        let editor = editor.unwrap();
        let offset = editor.cursor().with_untracked(|c| c.offset());
        editor.editor.line_of_offset(offset)
    });
    let type_a_letter = |lapce: &mut lapce_app::test_support::HeadlessLapce| {
        let window = lapce.app.windows()[0];
        let letter = winit::event::Ime::Commit("4".to_string());
        let event = winit::event::WindowEvent::Ime(letter);
        lapce.app.send_window_event(window, event);
    };
    lapce.with_headless(move |lapce| {
        let doc = doc(lapce);
        let mut parsed = std::collections::HashSet::new();
        for _ in 0..200 {
            type_a_letter(lapce);
            let _ = lapce.app.settle_within(Duration::ZERO);
            std::thread::sleep(Duration::from_millis(3));
            doc.syntax().with_untracked(|syntax| {
                parsed.insert(syntax.rev);
                let text = doc.buffer.with_untracked(|b| b.to_string());
                for (range, style) in syntax.styles.as_ref().unwrap().iter() {
                    let part = &text[range.start()..range.end()];
                    let is_string = style.fg_color.as_deref() == Some("string");
                    assert_eq!(part.starts_with('"'), is_string, "{part}");
                }
            });
        }
        // The first is that of the text before.
        assert!(parsed.len() > 2, "{parsed:?} while typing");
        // The second finds the parse of the first.
        type_a_letter(lapce);
        type_a_letter(lapce);
        // What is painted till the parse has ended.
        doc.line_style(typed_in);
    });
    lapce.wait_until_app("the last parse", is_parsed);
    lapce.with_headless(move |lapce| {
        let doc = doc(lapce);
        let mut anew = json();
        let text = doc.buffer.with_untracked(|b| b.to_string());
        anew.parse(1, text.into(), None).unwrap();
        let colours = |syntax: &Syntax| {
            let styles = syntax.styles.as_ref().unwrap().iter();
            styles
                .map(|(range, style)| (range, style.fg_color.clone()))
                .collect::<Vec<_>>()
        };
        doc.syntax().with_untracked(|syntax| {
            assert_eq!(syntax.rev, doc.rev());
            assert_eq!(colours(syntax), colours(&anew));
        });
        let (start, end) = doc.buffer.with_untracked(|b| {
            (b.offset_of_line(typed_in), b.offset_of_line(typed_in + 1))
        });
        let of_the_line: Vec<_> = colours(&anew)
            .into_iter()
            .filter(|(range, _)| range.start() >= start && range.end() <= end)
            .map(|(range, _)| (range.start() - start, range.end() - start))
            .collect();
        assert!(of_the_line.iter().any(|(start, end)| end - start > 200));
        let painted = doc.line_style(typed_in);
        let painted: Vec<_> = painted
            .iter()
            .map(|style| (style.start, style.end))
            .filter(|(_, painted_to)| *painted_to <= end - start)
            .collect();
        assert_eq!(painted, of_the_line);

        // The empty line is as deep as the list around its own, also in a text that has no parse
        // yet.
        let empty = doc.buffer.with_untracked(|b| b.last_line()) - 1;
        let list = |doc: &std::rc::Rc<lapce_app::doc::Doc>, line| {
            let editor = floem::views::editor::id::EditorId::next();
            doc.styling().indent_line(editor, line, "\n")
        };
        assert_eq!(list(&doc, empty), empty - 3);
        let start = lapce_core::selection::Selection::caret(
            0,
            lapce_core::cursor::CursorAffinity::Backward,
        );
        let edit_type = lapce_core::editor::EditType::InsertChars;
        doc.do_raw_edit(&[(start, "1\n2\n3\n")], edit_type);
        assert_eq!(list(&doc, empty + 3), empty);

        // A parse of the text in the old language runs now.
        doc.set_syntax(Syntax::from_language(LapceLanguage::PlainText));
        doc.parse_anew();
    });
    lapce.never(
        Duration::from_secs(1),
        "the answer in the old language",
        || false,
    );
    lapce.with_headless(move |lapce| {
        doc(lapce).syntax().with_untracked(|syntax| {
            assert_eq!(syntax.language, LapceLanguage::PlainText);
            assert!(syntax.styles.is_none());
        });
    });
}

/// Each asks the proxy for hints, code actions and more, and gets errors, as nobody serves the file.
fn twenty_letters_leave_nobody_behind_who_holds_the_document() {
    let mut lapce = Lapce::start(two_files());
    editor_on_a_txt(&mut lapce);
    lapce.focus_editor();
    let holders = |lapce: &Lapce| {
        use floem::reactive::SignalGet;
        read_first_tab(lapce, |tab| {
            let editor = tab.main_split.active_editor.get_untracked().unwrap();
            // A copy of the document has the one, a handle to it the other.
            let doc = std::rc::Rc::strong_count(&editor.doc());
            (std::rc::Rc::strong_count(&tab.common), doc)
        })
    };
    let type_a_letter = |lapce: &mut Lapce| {
        lapce.press_key("x", &[]);
        lapce.settle();
        std::thread::sleep(Duration::from_millis(20));
        lapce.settle();
    };
    type_a_letter(&mut lapce);
    let before = holders(&lapce);
    for _ in 0..20 {
        type_a_letter(&mut lapce);
    }
    assert_eq!(holders(&lapce), before);
}

fn a_file_deleted_outside_is_marked_with_the_theme_color_settings_closed_before() {
    let mut lapce = Lapce::start(
        Fixture::new()
            .file("a.txt", "alpha\n")
            .file("b.txt", "beta\n"),
    );
    open_confirmed(&mut lapce, "a.txt");
    open_and_close_theme_colors(&mut lapce);
    let path = lapce.fixture.workspace().join("a.txt");
    with_first_tab(&mut lapce, move |tab| {
        let deleted = lapce_rpc::core::FileChanged::Delete;
        tab.main_split.open_file_changed(&path, &deleted, None);
    });
    lapce.settle();
    assert!(has_node(&lapce.snapshot(), &gone("a.txt")));
    assert_eq!(lapce.document_text("a.txt").as_deref(), Some("alpha\n"));
}

fn files_close_and_are_renamed_with_the_theme_color_settings_closed_before() {
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    open_confirmed(&mut lapce, "a.txt");
    open_and_close_theme_colors(&mut lapce);
    let close = |lapce: &mut Lapce| {
        with_first_tab(lapce, |tab| {
            tab.main_split.editor_tab_child_close_active();
        });
        lapce.settle();
    };
    open_an_untitled_file(&mut lapce);
    close(&mut lapce);

    let (from, to) = (
        lapce.fixture.workspace().join("a.txt"),
        lapce.fixture.workspace().join("b.txt"),
    );
    with_first_tab(&mut lapce, move |tab| {
        tab.common.internal_command.send(
            lapce_app::command::InternalCommand::FinishRenamePath {
                current_path: from,
                new_path: to,
            },
        );
    });
    lapce.wait_for("the tab has the file's new name", |o| {
        count_nodes(o, "Label value=\"b.txt\"") > 1
            && !has_node(o, "Label value=\"a.txt\"")
    });

    lapce.focus_editor();
    lapce.type_text("x");
    lapce.settle();
    close(&mut lapce);
    lapce.wait_for("the question about the unsaved text", |o| {
        has_node(o, "Label value=\"Save\"")
    });
}

fn a_renamed_file_that_is_deleted_is_marked() {
    let mut lapce = Lapce::start(two_files());
    open_confirmed(&mut lapce, "a.txt");
    rename(&mut lapce, "a.txt", "z.txt");
    deleted_and_saved_again(&mut lapce, "alpha\n");
}

fn an_untitled_file_deleted_after_its_first_save_is_marked() {
    let mut lapce = Lapce::start(two_files());
    open_an_untitled_file(&mut lapce);
    type_unsaved(&mut lapce, "NEW");
    save_untitled_as(&mut lapce, "z.txt");
    wait_saved(&mut lapce, "z.txt", "NEW");
    deleted_and_saved_again(&mut lapce, "NEW");
}

fn deleted_and_saved_again(lapce: &mut Lapce, text: &str) {
    std::fs::remove_file(lapce.fixture.workspace().join("z.txt")).unwrap();
    lapce.wait_for("z.txt's mark", |o| has_node(o, &gone("z.txt")));
    assert_eq!(editors_on(lapce, "z.txt")[0].text, text);
    save(lapce);
    wait_saved(lapce, "z.txt", text);
}

fn an_edit_on_its_way_as_an_untitled_file_is_saved_is_saved_too() {
    let mut lapce = Lapce::start(two_files());
    open_an_untitled_file(&mut lapce);
    type_unsaved(&mut lapce, "NEW");
    let z = lapce.fixture.workspace().join("z.txt");
    with_first_tab(&mut lapce, move |tab| {
        use floem::reactive::SignalGet;
        use lapce_core::{
            cursor::CursorAffinity, editor::EditType, selection::Selection,
        };
        let editor = tab.main_split.active_editor.get_untracked().unwrap();
        tab.main_split.save_as(editor.doc(), z, || {});
        let start = Selection::caret(0, CursorAffinity::Backward);
        editor
            .doc()
            .do_raw_edit(&[(start, "typed ")], EditType::InsertChars);
    });
    wait_saved(&mut lapce, "z.txt", "typed NEW");
    assert!(!editors_on(&lapce, "z.txt")[0].changed);
    type_and_save(&mut lapce, "z.txt", "x");
}

fn unsaved_text_of_a_file_on_disk_is_restored_unmarked() {
    let fixture = two_files();
    let mut lapce = Lapce::start(fixture.clone());
    open_confirmed(&mut lapce, "a.txt");
    type_unsaved(&mut lapce, "NEW ");
    drop(lapce);
    let mut lapce = Lapce::start(autosaving(fixture));
    lapce.settle();
    assert!(!has_node(&lapce.snapshot(), &gone("a.txt")), "marked");
    assert_eq!(editors_on(&lapce, "a.txt")[0].text, "NEW alpha\n");
    pass_autosaves(&mut lapce);
    type_unsaved(&mut lapce, "x");
    pass_autosaves(&mut lapce);
    wait_saved(&mut lapce, "a.txt", "xNEW alpha\n");
}

/// A file that was not there when it was opened, came by `how`, and is then deleted.
fn came_and_went(how: impl FnOnce(&mut Lapce, &std::path::Path)) {
    let fixture = two_files();
    let new = fixture.workspace().join("new.txt");
    let mut lapce = Lapce::start(fixture.clone());
    open_path(&mut lapce, new.clone());
    how(&mut lapce, &new);
    type_unsaved(&mut lapce, "MORE ");
    std::fs::remove_file(&new).unwrap();
    wait_deleted(&mut lapce, "new.txt");
    drop(lapce);
    let mut lapce = Lapce::start(autosaving(fixture));
    lapce.settle();
    pass_autosaves(&mut lapce);
    type_unsaved(&mut lapce, "x");
    pass_autosaves(&mut lapce);
    assert!(!new.exists(), "autosave wrote a deleted file");
    assert!(
        has_node(&lapce.snapshot(), &gone("new.txt")),
        "no mark after a restart"
    );
}

fn a_new_file_saved_and_deleted_is_marked_after_a_restart() {
    came_and_went(|lapce, _| {
        type_unsaved(lapce, "text ");
        save(lapce);
        wait_saved(lapce, "new.txt", "text ");
    });
}

fn a_new_file_made_by_another_program_and_deleted_is_marked_after_a_restart() {
    came_and_went(|lapce, new| {
        std::fs::write(new, "theirs\n").unwrap();
        lapce.wait_until_app("their text", |l| {
            editors_on(l, "new.txt")[0].text == "theirs\n"
        });
    });
}

/// Windows moves no folder above a file that Lapce watches.
#[cfg(not(windows))]
fn a_folder_moved_away_and_back_marks_and_unmarks_its_file() {
    let mut lapce = Lapce::start(two_files().file("d/e/c.txt", "c\n"));
    let workspace = lapce.fixture.workspace().to_path_buf();
    open_path(&mut lapce, workspace.join("d/e/c.txt"));
    lapce.settle();
    let away = tempfile::tempdir_in(workspace.parent().unwrap()).unwrap();
    std::fs::rename(workspace.join("d"), away.path().join("d")).unwrap();
    lapce.wait_for("c.txt's mark", |o| has_node(o, &gone("c.txt")));
    std::fs::rename(away.path().join("d"), workspace.join("d")).unwrap();
    lapce.wait_for("no mark", |o| !has_node(o, &gone("c.txt")));
}

#[cfg(unix)]
fn let_saves_fail(_: &std::path::Path, fail: bool) {
    limit_file_size(fail.then_some(0));
}

#[cfg(windows)]
fn let_saves_fail(file: &std::path::Path, fail: bool) {
    let mut permissions = std::fs::metadata(file).unwrap().permissions();
    permissions.set_readonly(fail);
    std::fs::set_permissions(file, permissions).unwrap();
}

fn an_autosave_that_fails_again_after_a_save_says_so_again() {
    let mut lapce = Lapce::start(autosaving(two_files()));
    open_confirmed(&mut lapce, "a.txt");
    let a = lapce.fixture.workspace().join("a.txt");
    let mut told = Vec::new();
    for text in ["1", "2"] {
        let_saves_fail(&a, true);
        type_unsaved(&mut lapce, text);
        pass_autosaves(&mut lapce);
        told.push(messages(&lapce).len());
        let_saves_fail(&a, false);
        type_unsaved(&mut lapce, "x");
        pass_autosaves(&mut lapce);
        assert!(!editors_on(&lapce, "a.txt")[0].changed, "saved");
    }
    // The first message is still shown.
    assert_eq!(told, [1, 2]);
}

fn a_save_evens_the_line_endings_out() {
    let text = "one\r\ntwo\nthree\r\nfour\r\n";
    let mut lapce = Lapce::start(two_files().file("m.txt", text));
    open_confirmed(&mut lapce, "m.txt");
    type_unsaved(&mut lapce, "t");
    save(&mut lapce);
    let text = on_disk(&lapce, "m.txt").unwrap();
    assert!(text.starts_with("tone"), "{text:?}");
    let (crlf, lf) = (text.matches("\r\n").count(), text.matches('\n').count());
    assert!(crlf == 0 || crlf == lf, "still mixed: {text:?}");
    assert_eq!(text, active_editor_text(&lapce));
    assert!(!editors_on(&lapce, "m.txt")[0].changed);
}

fn changes_just_before_a_folder_is_renamed_are_taken() {
    const FILES: usize = 40;
    let files = (0..FILES).map(|n| format!("f{n}.txt"));
    let fixture = files.clone().fold(two_files(), |fixture, name| {
        fixture.file(&format!("dir/{name}"), "old\n")
    });
    let mut lapce = Lapce::start(fixture);
    let workspace = lapce.fixture.workspace().to_path_buf();
    lapce.settle();
    let paths: Vec<_> = files
        .clone()
        .map(|name| workspace.join("dir").join(name))
        .collect();
    with_first_tab(&mut lapce, |tab| {
        for path in paths {
            let location = lapce_app::editor::location::EditorLocation {
                path,
                position: None,
                scroll_offset: None,
                // Each in a tab of its own.
                ignore_unconfirmed: true,
                same_editor_tab: false,
            };
            tab.main_split.jump_to_location(location, None);
        }
    });
    for (from, to, text) in [
        ("dir", "moved", "theirs\n"),
        ("moved", "dir", "theirs again\n"),
    ] {
        for name in files.clone() {
            std::fs::write(workspace.join(from).join(name), text).unwrap();
        }
        rename(&mut lapce, from, to);
        lapce.wait_until_app("every file shows the new text", |lapce| {
            files.clone().all(|name| {
                let editors = editors_on(lapce, &format!("{to}/{name}"));
                editors.len() == 1 && editors[0].text == text
            })
        });
    }
}

#[cfg(unix)]
fn a_rename_that_fails_on_the_disk_keeps_the_file_watched() {
    let mut lapce = Lapce::start(two_files());
    open_confirmed(&mut lapce, "a.txt");
    // Too long for any disk, whoever asks.
    let name = format!("{}.txt", "z".repeat(300));
    ask_for_rename(&mut lapce, "a.txt", &name);
    lapce.settle();
    assert_eq!(on_disk(&lapce, "a.txt").as_deref(), Some("alpha\n"));
    assert_eq!(on_disk(&lapce, &name), None);
    for text in ["theirs\n", "theirs again\n"] {
        write_from_outside(&mut lapce, "a.txt", text);
    }
    type_and_save(&mut lapce, "a.txt", "x");
}

/// A Lapce that panics as it starts, before it opens a window or takes a lock file.
struct Crashing {
    profile: tempfile::TempDir,
}

impl Crashing {
    fn new() -> Crashing {
        Crashing {
            profile: tempfile::tempdir().unwrap(),
        }
    }

    fn logs(&self) -> std::path::PathBuf {
        self.profile.path().join("data").join("logs")
    }

    fn notice(&self) -> std::path::PathBuf {
        self.profile.path().join("notice")
    }

    /// `lapce` with `args`, told to panic as `how` says.
    fn command(&self, how: &str, args: &[&str]) -> std::process::Command {
        use lapce_app::app::crash::testing::{NOTICE_VAR, PANIC_VAR};
        let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_lapce"));
        command
            .args(args)
            .arg("--profile-dir")
            .arg(self.profile.path())
            .env(PANIC_VAR, how)
            .env(NOTICE_VAR, self.notice())
            // Lapce takes its environment from a login shell when this names one.
            .env_remove("SHELL")
            .env_remove("RUST_BACKTRACE")
            .stdin(std::process::Stdio::null());
        command
    }

    /// Runs Lapce in the foreground to its end.
    fn run(&self, how: &str) -> std::process::Output {
        self.command(how, &["--wait"]).start_for_output().unwrap()
    }

    /// Every file in the logs directory with a crash file's prefix, oldest first.
    fn files(&self) -> Vec<std::path::PathBuf> {
        let mut files: Vec<_> = std::fs::read_dir(self.logs())
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| {
                let name = path.file_name().unwrap().to_string_lossy();
                name.starts_with("crash-")
            })
            .collect();
        files.sort();
        files
    }

    /// The text of the only crash file.
    #[track_caller]
    fn report(&self) -> String {
        let files = self.files();
        assert_eq!(files.len(), 1, "{files:?}");
        std::fs::read_to_string(&files[0]).unwrap()
    }

    fn notices(&self) -> String {
        std::fs::read_to_string(self.notice()).unwrap_or_default()
    }
}

#[track_caller]
fn wait_for_file(path: &std::path::Path) -> String {
    let started = std::time::Instant::now();
    loop {
        match std::fs::read_to_string(path) {
            Ok(text) if text.ends_with('\n') => return text,
            _ if started.elapsed() > Duration::from_secs(60) => {
                panic!("nothing in {}", path.display())
            }
            _ => std::thread::sleep(Duration::from_millis(20)),
        }
    }
}

fn a_panic_of_a_normally_started_lapce_leaves_its_backtrace() {
    let lapce = Crashing::new();
    let started = lapce.command("str", &[]).start_for_output().unwrap();
    assert!(started.status.success(), "{started:?}");
    // The notice comes last.
    let notice = wait_for_file(&lapce.notice());
    let report = lapce.report();
    assert!(report.contains("panics_with_a_str"), "{report}");
    assert!(report.contains("Thread: main\n"), "{report}");
    assert!(report.contains("crash.rs:"), "{report}");
    let mut head = report.lines();
    assert!(
        head.next().unwrap().starts_with("The message can quote"),
        "{report}"
    );
    let build = head.next().unwrap();
    let (version, target) = (lapce_core::meta::VERSION, lapce_core::meta::TARGET);
    assert_eq!(build, format!("Lapce {version} for {target}"));
    let file = lapce.files()[0].display().to_string();
    assert!(notice.contains("a test's panic"), "{notice}");
    assert!(notice.contains(&file), "{notice}");
    assert!(!notice.contains("closed"), "{notice}");
    let stderr = std::fs::read_to_string(lapce.logs().join("stderr.log")).unwrap();
    assert!(stderr.contains("a test's panic"), "{stderr}");
    // A thread of its own writes the day's log.
    let started = std::time::Instant::now();
    loop {
        let logged = std::fs::read_dir(lapce.logs())
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().starts_with("lapce."))
            .map(|e| std::fs::read_to_string(e.path()).unwrap())
            .collect::<String>();
        let lines = logged
            .lines()
            .filter(|l| l.contains("ERROR"))
            .filter(|l| l.contains("a test's panic") && l.contains(&file))
            .count();
        if lines == 1 {
            break;
        }
        assert!(started.elapsed() < Duration::from_secs(10), "{logged}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// As the Dock, Finder and `open` start it. The Dock can give the child of a start its own icon.
#[cfg(target_os = "macos")]
fn a_lapce_started_by_launchd_goes_on_in_its_process() {
    use std::os::unix::fs::PermissionsExt;
    let lapce = Crashing::new();
    std::fs::create_dir_all(lapce.logs()).unwrap();
    std::fs::write(lapce.logs().join("stderr.log"), "of the last run\n").unwrap();
    // Each process asks it for its environment.
    let shell = lapce.profile.path().join("shell");
    let asked = lapce.profile.path().join("asked");
    let script = format!(
        "#!/bin/sh\necho \"$PPID $LAPCE_LOG\" >> '{}'\nexec printenv\n",
        asked.display()
    );
    std::fs::write(&shell, script).unwrap();
    std::fs::set_permissions(&shell, std::fs::Permissions::from_mode(0o755))
        .unwrap();
    let command = lapce.command("str", &[]);
    // Lapce starts once the parent is gone and launchd has taken its place.
    let parent_is_gone = lapce.profile.path().join("parent-is-gone");
    let mut orphan = std::process::Command::new("/bin/sh");
    orphan
        .args([
            "-c",
            r#"(until [ -e "$GONE" ]; do sleep 0.1; done; exec "$0" "$@") &"#,
        ])
        .arg(command.get_program())
        .args(command.get_args())
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    for (name, value) in command.get_envs() {
        match value {
            Some(value) => orphan.env(name, value),
            None => orphan.env_remove(name),
        };
    }
    let started = orphan
        .env("SHELL", &shell)
        .env("GONE", &parent_is_gone)
        .start_for_status()
        .unwrap();
    assert!(started.success(), "{started:?}");
    std::fs::write(&parent_is_gone, "").unwrap();
    // The notice comes last.
    wait_for_file(&lapce.notice());
    let asked = std::fs::read_to_string(asked).unwrap();
    let asked: Vec<_> = asked
        .lines()
        .map(|line| line.split_once(' ').unwrap().1)
        .collect();
    assert_eq!(asked, ["lapce_app::app=error,off"], "one process");
    let stderr = std::fs::read_to_string(lapce.logs().join("stderr.log")).unwrap();
    assert!(stderr.contains("a test's panic"), "{stderr}");
    assert!(!stderr.contains("of the last run"), "{stderr}");
}

fn a_crash_file_has_the_message_whatever_its_type() {
    for (how, message) in [
        ("str", "Message: a test's panic\n"),
        ("string", "Message: a test's panic, number 7.\n"),
        ("value", "Message: <the panic's payload is not text>\n"),
    ] {
        let lapce = Crashing::new();
        let ended = lapce.run(how);
        assert_eq!(ended.status.code(), Some(101), "{ended:?}");
        let report = lapce.report();
        assert!(report.contains(message), "{how}: {report}");
    }
}

/// One on rayon's threads, as the parse of a file is.
fn a_job_that_panics_leaves_a_crash_file_and_lapce_goes_on() {
    let lapce = Crashing::new();
    let ended = lapce.run("a job");
    assert!(ended.status.success(), "{ended:?}");
    let report = lapce.report();
    assert!(
        report.contains("Message: a test's panic, number 1.\n"),
        "{report}"
    );
    assert!(lapce.notices().contains("number 1."), "{}", lapce.notices());
}

fn a_later_run_names_the_function_at_an_address_in_a_crash_file() {
    let lapce = Crashing::new();
    lapce.run("str");
    let report = lapce.report();
    let lines: Vec<_> = report.lines().collect();
    let at = lines
        .iter()
        .position(|line| {
            let name = line.rsplit_once("+0x").map_or(*line, |(name, _)| name);
            name.ends_with("::panics_with_a_str")
        })
        .unwrap_or_else(|| panic!("{report}"));
    // Only Windows says where a symbol starts, and a name with a line needs none.
    let has_line = lines[at + 1].trim_start().starts_with("at ");
    assert_eq!(
        lines[at].contains("+0x"),
        cfg!(windows) && !has_line,
        "{report}"
    );
    let (module, address) = lines[at - 1].rsplit_once('+').expect(&report);
    assert!(module.contains(": lapce"), "{report}");
    let named = lapce
        .command("no panic", &["--wait"])
        .env(lapce_app::app::crash::testing::NAME_VAR, address)
        .start_for_output()
        .unwrap();
    let names = String::from_utf8_lossy(&named.stdout);
    // Lapce logs to its standard output too.
    assert_eq!(names.lines().last(), Some(lines[at].trim()), "{named:?}");
}

fn an_abort_leaves_the_first_message_in_the_crash_file() {
    let lapce = Crashing::new();
    let ended = lapce.run("cannot unwind");
    assert!(!ended.status.success(), "{ended:?}");
    assert_ne!(ended.status.code(), Some(101), "it unwound: {ended:?}");
    let report = lapce.report();
    let messages: Vec<_> = report
        .lines()
        .filter_map(|line| line.strip_prefix("Message: "))
        .collect();
    assert_eq!(
        messages,
        ["a test's panic", "panic in a function that cannot unwind"]
    );
}

fn two_panics_share_a_crash_file_which_takes_twenty() {
    for (how, reports) in [("two threads", 1..=2), ("21 times", 1..=20)] {
        let lapce = Crashing::new();
        let ended = lapce.run(how);
        assert!(ended.status.success(), "{ended:?}");
        let report = lapce.report();
        let mut messages: Vec<_> = report
            .lines()
            .filter_map(|line| line.strip_prefix("Message: "))
            .collect();
        if how == "two threads" {
            messages.sort();
        }
        let expected: Vec<_> = reports
            .map(|n| format!("a test's panic, number {n}."))
            .collect();
        assert_eq!(messages, expected, "{how}");
        assert_eq!(report.matches("\nBacktrace:\n").count(), expected.len());
        let notices = lapce.notices();
        assert_eq!(
            notices.matches("Lapce hit an error").count(),
            1,
            "{notices}"
        );
        let stderr = String::from_utf8_lossy(&ended.stderr);
        let last = if how == "21 times" { 21 } else { 2 };
        assert!(stderr.contains(&format!("number {last}.")), "{stderr}");
    }
}

fn a_panic_on_the_main_thread_waits_for_the_notice_of_an_earlier_one() {
    for how in ["1 thread, then main", "20 threads, then main"] {
        let lapce = Crashing::new();
        let ended = lapce.run(how);
        assert_eq!(ended.status.code(), Some(101), "{how}: {ended:?}");
        let notices = lapce.notices();
        assert!(notices.contains("number 1."), "{how}: {notices:?}");
    }
}

fn a_later_start_leaves_a_crash_file_as_it_was() {
    let lapce = Crashing::new();
    lapce.run("str");
    let report = lapce.report();
    let ended = lapce.run("no panic");
    assert!(ended.status.success(), "{ended:?}");
    assert_eq!(lapce.report(), report);
}

fn the_newest_ten_crash_files_stay_and_no_other_file_goes() {
    let lapce = Crashing::new();
    std::fs::create_dir_all(lapce.logs()).unwrap();
    // A higher process id on an older file: the time decides, not the name's end.
    let old: Vec<_> = (0..10)
        .map(|n| format!("crash-20200101-00000{n}-{}.log", 900 - n))
        .collect();
    let others = [
        "crash-notes.log",
        "crash-20190101-000000-1.log.bak",
        "a.txt",
    ];
    for name in old.iter().map(String::as_str).chain(others) {
        std::fs::write(lapce.logs().join(name), name).unwrap();
    }
    lapce.run("str");
    let there = |name: &str| lapce.logs().join(name).exists();
    assert!(!there(&old[0]), "the oldest stayed");
    for name in old[1..].iter().map(String::as_str).chain(others) {
        assert!(there(name), "{name} went");
    }
    assert_eq!(lapce.files().len(), 10 + 2, "{:?}", lapce.files());
}

fn with_no_crash_file_the_message_and_backtrace_go_to_stderr() {
    let lapce = Crashing::new();
    std::fs::create_dir_all(lapce.profile.path().join("data")).unwrap();
    std::fs::write(lapce.logs(), "a file where the directory goes").unwrap();
    let ended = lapce.run("string");
    assert_eq!(ended.status.code(), Some(101), "{ended:?}");
    let stderr = String::from_utf8_lossy(&ended.stderr);
    assert!(
        stderr.contains("Message: a test's panic, number 7."),
        "{stderr}"
    );
    assert!(stderr.contains("panics_with_a_string"), "{stderr}");
}

fn a_panic_that_is_caught_as_an_error_leaves_no_crash_file() {
    let left = catch_crashes();
    let caught = lapce_core::panics::or_error(|| panic!("no such program"));
    let caught: Result<(), String> = caught;
    assert_eq!(caught, Err("no such program".to_string()));
    assert_eq!(crashes_in(&left), 0);

    // One of another thread meanwhile is a crash.
    let left = catch_crashes();
    let other = || std::thread::spawn(|| panic!("a fault")).join().is_err();
    assert_eq!(lapce_core::panics::or_error(other), Ok(true));
    assert_eq!(crashes_in(&left), 1);
}

/// Has every panic of this process write a crash file to the folder returned.
fn catch_crashes() -> tempfile::TempDir {
    let left = tempfile::tempdir().unwrap();
    lapce_app::app::crash::install(Some(left.path().to_path_buf()), false);
    left
}

/// How many panics `left` has. Checks too that one now does leave its file there.
fn crashes_in(left: &tempfile::TempDir) -> usize {
    let count = || {
        std::fs::read_dir(left.path())
            .unwrap()
            .map(|entry| std::fs::read_to_string(entry.unwrap().path()).unwrap())
            .map(|text| text.matches("Message: ").count())
            .sum::<usize>()
    };
    let before = count();
    let _ = std::panic::catch_unwind(|| panic!("a panic to be written"));
    let _ = std::panic::take_hook();
    assert_eq!(count(), before + 1, "a panic was not written");
    before
}

fn save_all_over_a_closed_editor_saves_the_others_and_does_not_panic() {
    let left = catch_crashes();
    let mut lapce = Lapce::start(
        Fixture::new()
            .file("a.txt", "alpha\n")
            .file("b.txt", "beta\n"),
    );
    for file in ["a.txt", "b.txt"] {
        open_confirmed(&mut lapce, file);
        lapce.focus_editor();
        lapce.type_text("x");
        lapce.settle();
    }
    lapce.with_headless(|lapce| {
        use lapce_app::command::LapceWorkbenchCommand;
        let tab = first_tab(lapce);
        let editors = tab.main_split.editors;
        // Editors are visited in the order of their hash: some of these come first.
        for _ in 0..20 {
            let editor = editors.make_local(tab.scope, tab.common.clone());
            editor.scope.dispose();
        }
        tab.run_workbench_command(LapceWorkbenchCommand::SaveAll, None);
    });
    let workspace = lapce.fixture.workspace().to_path_buf();
    lapce.wait_until("both files are saved", move || {
        [("a.txt", "alpha\nx"), ("b.txt", "beta\nx")]
            .iter()
            .all(|(file, text)| {
                std::fs::read_to_string(workspace.join(file)).unwrap() == *text
            })
    });
    assert_eq!(crashes_in(&left), 0);
}

fn lapce_starts_with_no_file_for_its_output() {
    let lapce = Crashing::new();
    std::fs::create_dir_all(lapce.profile.path().join("data")).unwrap();
    std::fs::write(lapce.logs(), "a file where the directory goes").unwrap();
    let started = lapce.command("str", &[]).start_for_output().unwrap();
    assert!(started.status.success(), "{started:?}");
    let notice = wait_for_file(&lapce.notice());
    assert!(notice.contains("a test's panic"), "{notice}");
    assert!(!notice.contains("Details"), "{notice}");
}

fn a_plugin_that_does_not_fit_is_an_error_and_no_panic() {
    let volt = |name: &str| {
        format!(
            "name = \"{name}\"\nversion = \"0.1.0\"\ndisplay-name = \"{name}\"\n\
             author = \"test\"\ndescription = \"test\"\nwasm = \"lapce.wasm\"\n\
             [activation]\nworkspace-contains = [\"**/*.txt\"]\n"
        )
    };
    let mut fixture = Fixture::new()
        .file("a.txt", "alpha\n")
        .language_server(crate::language_server::Script::new());
    let bad = [
        ("no-function", "(module (memory (export \"memory\") 1))"),
        (
            "another-type",
            "(module (func (export \"handle_rpc\") (param i32)))",
        ),
    ];
    for (name, wasm) in bad {
        fixture = fixture.plugin(
            &format!("test.{name}"),
            &[
                ("volt.toml", volt(name).as_bytes()),
                ("lapce.wasm", wasm.as_bytes()),
            ],
        );
    }
    let left = catch_crashes();
    let mut lapce = Lapce::start(fixture);
    let profile = lapce.fixture.profile().to_path_buf();
    lapce.wait_until("an error for each plugin that does not fit", move || {
        let logged = logged(&profile);
        bad.iter().all(|(name, _)| {
            logged.lines().any(|line| {
                line.contains("ERROR")
                    && line.contains(&format!("plugin test.{name} does not"))
            })
        })
    });
    open_confirmed(&mut lapce, "a.txt");
    let fixture = lapce.fixture.clone();
    lapce.wait_until("the other plugin's server runs", move || {
        !fixture.server_received().is_empty()
    });
    assert_eq!(crashes_in(&left), 0);
}

#[cfg(feature = "automation")]
fn under_automation_a_crash_shows_no_notice() {
    let lapce = Crashing::new();
    let ended = lapce
        .command("str", &["--automation"])
        .start_for_output()
        .unwrap();
    assert_eq!(ended.status.code(), Some(101), "{ended:?}");
    assert!(lapce.report().contains("a test's panic"));
    assert_eq!(lapce.notices(), "");
}

#[cfg(all(unix, not(target_os = "macos")))]
fn a_crash_notice_goes_to_notify_send() {
    use std::os::unix::fs::PermissionsExt;
    let lapce = Crashing::new();
    let programs = lapce.profile.path().join("programs");
    std::fs::create_dir(&programs).unwrap();
    let program = programs.join("notify-send");
    let shown = lapce.profile.path().join("shown");
    // Versions of notify-send before 0.8 end at an option they do not know.
    let script = format!(
        "#!/bin/sh\nwhile [ \"$1\" != -- ]; do\ncase \"$1\" in\n\
         -a|-i|-c|-u) shift 2;;\n*) exit 1;;\nesac\ndone\nshift\n\
         printf '%s\\n' \"$@\" > '{}'\n",
        shown.display()
    );
    std::fs::write(&program, script).unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755))
        .unwrap();
    for path in [programs.as_path(), std::path::Path::new("/nonexistent")] {
        let ended = lapce
            .command("value", &["--wait"])
            .env_remove(lapce_app::app::crash::testing::NOTICE_VAR)
            .env("PATH", path)
            .start_for_output()
            .unwrap();
        assert_eq!(ended.status.code(), Some(101), "{ended:?}");
        if path == programs {
            let shown = wait_for_file(&shown);
            assert!(shown.starts_with("Lapce hit an error\n"), "{shown}");
            assert!(shown.contains("&lt;the panic's payload"), "{shown}");
            let file = lapce.files()[0].display().to_string();
            assert!(shown.contains(&file), "{shown}");
        }
    }
}

fn an_untitled_file_saved_once_and_deleted_is_marked_after_a_restart() {
    let fixture = two_files();
    let mut lapce = Lapce::start(fixture.clone());
    open_an_untitled_file(&mut lapce);
    type_unsaved(&mut lapce, "NEW ");
    save_untitled_as(&mut lapce, "z.txt");
    wait_saved(&mut lapce, "z.txt", "NEW ");
    type_unsaved(&mut lapce, "MORE ");
    let z = fixture.workspace().join("z.txt");
    std::fs::remove_file(&z).unwrap();
    wait_deleted(&mut lapce, "z.txt");
    drop(lapce);
    let mut lapce = Lapce::start(autosaving(fixture));
    lapce.settle();
    pass_autosaves(&mut lapce);
    type_unsaved(&mut lapce, "x");
    pass_autosaves(&mut lapce);
    assert!(!z.exists(), "autosave wrote a deleted file");
    assert!(
        has_node(&lapce.snapshot(), &gone("z.txt")),
        "no mark after a restart"
    );
}

fn a_server_is_told_the_language_of_the_new_name() {
    use crate::language_server::Script;
    let fixture = two_files().file("x.rs", "fn main() {}\n");
    let mut lapce = Lapce::start(fixture.language_server(Script::new()));
    open_confirmed(&mut lapce, "a.txt");
    open_confirmed(&mut lapce, "x.rs");
    rename(&mut lapce, "x.rs", "x.txt");
    let fixture = lapce.fixture.clone();
    let told = move |name: &str| {
        fixture.server_received().into_iter().find_map(|m| {
            let document = &m["params"]["textDocument"];
            let is_it = m["method"] == "textDocument/didOpen"
                && document["uri"].as_str()?.ends_with(name);
            is_it.then(|| document["languageId"].as_str().unwrap().to_string())
        })
    };
    lapce.wait_until("x.txt opened", || told("x.txt").is_some());
    assert_eq!(told("x.txt"), told("a.txt"));
}

/// Moves the headless clock on by `millis`.
pub fn pass_time(lapce: &mut Lapce, millis: u64) {
    lapce.with_headless(move |lapce| {
        lapce.app.advance_clock(Duration::from_millis(millis))
    });
    lapce.settle();
}

fn a_hover_is_asked_for_where_the_pointer_rests() {
    use crate::language_server::Script;
    let line = "alpha alpha alpha alpha\n";
    let fixture = Fixture::new().file("a.txt", &line.repeat(6));
    let mut lapce = Lapce::start(fixture.language_server(Script::new()));
    editor_on_a_txt(&mut lapce);
    let fixture = lapce.fixture.clone();
    let received = move |method: &str| -> Vec<serde_json::Value> {
        let all = fixture.server_received().into_iter();
        all.filter(|m| m["method"] == method).collect()
    };
    lapce.wait_until("the server has the file", || {
        !received("textDocument/didOpen").is_empty()
    });
    let hovered = || -> Vec<u64> {
        let asked = received("textDocument/hover");
        asked
            .iter()
            .map(|m| m["params"]["position"]["line"].as_u64().unwrap())
            .collect()
    };

    let (x, y, ..) = lapce.node_bounds("MultilineTextInput");
    // The default font size and line height.
    let over = |line: f64| (x + 60.0, y + 13.0 * 1.5 * (line + 0.5));
    let rest = |lapce: &mut Lapce, (x, y): (f64, f64), millis: u64| {
        move_pointer(lapce, x, y);
        pass_time(lapce, millis);
    };
    rest(&mut lapce, over(1.0), 100);
    rest(&mut lapce, over(3.0), 1000);
    // Out of the editor in time.
    rest(&mut lapce, over(2.0), 100);
    rest(&mut lapce, (x + 60.0, 5.0), 1000);
    // Beside the text in time.
    rest(&mut lapce, over(2.0), 100);
    rest(&mut lapce, (x + 400.0, y + 60.0), 1000);
    rest(&mut lapce, over(4.0), 1000);
    lapce.wait_until("a hover on the line rested on last", || {
        hovered().contains(&4)
    });
    assert_eq!(hovered(), [3, 4], "the lines a hover was asked for");
}

/// Lapce with b.txt in a tab and a.txt in front, and a server that tells of every place in them.
fn hovered_files() -> Lapce {
    use crate::language_server::Script;
    let line = "alpha alpha alpha alpha\n";
    let fixture = Fixture::new()
        .file("a.txt", &line.repeat(6))
        .file("b.txt", "beta\n")
        .file("c.txt", &line.repeat(6));
    let script = Script::new().hover("told of alpha");
    let mut lapce = Lapce::start(fixture.language_server(script));
    open_confirmed(&mut lapce, "b.txt");
    editor_on_a_txt(&mut lapce);
    let fixture = lapce.fixture.clone();
    lapce.wait_until("the server has the file", || {
        let all = fixture.server_received();
        all.iter().any(|m| m["method"] == "textDocument/didOpen")
    });
    lapce
}

fn has_hover_box(outline: &str) -> bool {
    outline.contains("told of alpha")
}

/// Rests the pointer on the text of the rightmost editor until its hover box is there.
fn hover_over_the_text(lapce: &mut Lapce) {
    // Of the text, which can be scrolled.
    let (x, y, ..) = nodes(&lapce.snapshot())
        .filter(|node| node.starts_with("MultilineTextInput"))
        .filter_map(bounds)
        .max_by(|a, b| a.0.total_cmp(&b.0))
        .unwrap();
    move_pointer(lapce, x + 60.0, y + 13.0 * 1.5 * 5.5);
    pass_time(lapce, 1000);
    lapce.wait_for("the hover box", has_hover_box);
}

/// Opens `name` by the palette, which leaves the pointer where it is.
fn open_by_the_palette(lapce: &mut Lapce, name: &str) {
    lapce.press_command_key("p", &[]);
    lapce.settle();
    lapce.type_keys(name);
    lapce.settle();
    lapce.press_key("Enter", &[]);
    lapce.settle();
}

fn a_hover_box_goes_when_its_file_is_no_longer_in_front() {
    let mut lapce = hovered_files();
    let ways: [(&str, fn(&mut Lapce)); 3] = [
        ("another tab", |lapce| lapce.run_command("Next Editor Tab")),
        ("the settings", |lapce| lapce.run_command("Open Settings")),
        ("closed", |lapce| lapce.run_command("Split Close")),
    ];
    for (what, leave) in ways {
        open_confirmed(&mut lapce, "a.txt");
        hover_over_the_text(&mut lapce);
        leave(&mut lapce);
        lapce.settle();
        let outline = lapce.snapshot();
        assert!(!has_hover_box(&outline), "{what}: {outline}");
        open_confirmed(&mut lapce, "a.txt");
        assert!(!has_hover_box(&lapce.snapshot()), "{what}, and back");
    }
}

fn a_hover_box_goes_when_a_preview_takes_another_file() {
    let mut lapce = hovered_files();
    hover_over_the_text(&mut lapce);
    open_by_the_palette(&mut lapce, "c.txt");
    let outline = lapce.snapshot();
    let a = "Tab \"a.txt\"";
    assert!(!has_node(&outline, a), "c.txt took its place: {outline}");
    assert!(!has_hover_box(&outline), "{outline}");
}

fn a_hover_box_stays_while_another_split_changes() {
    let mut lapce = hovered_files();
    open_confirmed(&mut lapce, "a.txt");
    lapce.run_command("Split Vertical");
    hover_over_the_text(&mut lapce);
    // On the left, as the split leaves the focus there.
    lapce.run_command("Open Settings");
    let outline = lapce.snapshot();
    let (x, ..) = find_node(&outline, "Tab \"Settings\"")
        .and_then(bounds)
        .unwrap();
    let lists = nodes(&outline).filter(|node| node.starts_with("TabList"));
    let right = lists.filter_map(bounds).map(|b| b.0).fold(0.0, f64::max);
    assert!(x < right, "{outline}");
    assert!(has_hover_box(&outline), "{outline}");
}

fn a_late_answer_opens_no_hover_box() {
    use floem::reactive::{SignalGet, SignalUpdate};
    let ways: [fn(&mut Lapce); 2] = [
        |lapce| open_by_the_palette(lapce, "c.txt"),
        |lapce| lapce.run_command("Open Settings"),
    ];
    let mut lapce = hovered_files();
    for leave in ways {
        hover_over_the_text(&mut lapce);
        leave(&mut lapce);
        with_first_tab(&mut lapce, |tab| {
            let active = tab.common.hover.active;
            active.set(true);
            assert!(!active.get_untracked());
        });
        lapce.settle();
        assert!(!has_hover_box(&lapce.snapshot()));
    }
}

fn a_hover_box_shows_over_a_diff() {
    use crate::language_server::Script;
    let (old, new) = ("alpha\n".repeat(7), "alpha alpha alpha\n".repeat(7));
    let fixture = Fixture::new()
        .file("changed.txt", &old)
        .git("main", &[("changed.txt", new.as_str())]);
    let script = Script::new().hover("told of alpha");
    let mut lapce = Lapce::start(fixture.language_server(script));
    open_a_diff_editor(&mut lapce);
    let fixture = lapce.fixture.clone();
    lapce.wait_until("the server has the file", || {
        let all = fixture.server_received();
        all.iter().any(|m| m["method"] == "textDocument/didOpen")
    });
    let now = format!("MultilineTextInput value={new:?}");
    let outline = lapce.wait_for("the diff", |o| has_node(o, &now));
    let (x, y, ..) = find_node(&outline, &now).and_then(bounds).unwrap();
    // Below the notice in the window's corner.
    move_pointer(&lapce, x + 60.0, y + 13.0 * 1.5 * 5.5);
    pass_time(&mut lapce, 1000);
    lapce.wait_for("the hover box", |o| o.contains("told of alpha"));
}

fn a_setting_is_written_half_a_second_after_the_last_key() {
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    editor_on_a_txt(&mut lapce);
    lapce.run_command("Open Settings");
    let input = a_settings_input(&mut lapce);
    lapce.focus(input);
    lapce.settle();
    let path = lapce.fixture.profile().join("config").join("settings.toml");
    let written = || std::fs::read_to_string(&path).unwrap_or_default();
    let before = written();
    lapce.press_key("End", &[]);
    lapce.press_key("Backspace", &[]);
    pass_time(&mut lapce, 400);
    lapce.type_keys("7");
    pass_time(&mut lapce, 200);
    assert_eq!(written(), before, "200 ms after the last key");
    pass_time(&mut lapce, 400);
    lapce.wait_until("font-size = 17 in settings.toml", || {
        written().contains("font-size = 17")
    });
}
