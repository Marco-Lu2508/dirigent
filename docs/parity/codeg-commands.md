# Codeg command surface (parity checklist)

Generated from Codeg `src-tauri/src` at commit c38fc4d (v0.50.1, 2026-11-29): every `#[tauri::command]` and every
server route name. Codeg's server mode exposes the same commands as HTTP endpoints plus `/ws/events`.
Dirigent tracks each entry as `matching`, `partial`, `missing` or `dropped (out of scope)` during the parity audit.
Names describe behaviour only; no Codeg code is copied by this list.

Total: 767 entries in 96 groups.

## `personal` (71)

`personal_agent_activity`, `personal_agent_activity_dismiss`, `personal_agent_answer_plan`, `personal_agent_answer_question`, `personal_agent_ask_answer`, `personal_agent_avatar_png`, `personal_agent_bot_copy`, `personal_agent_bot_create`, `personal_agent_bot_delete`, `personal_agent_bot_impact`, `personal_agent_bots`, `personal_agent_cancel`, `personal_agent_cancel_turn`, `personal_agent_card_act`, `personal_agent_check_message`, `personal_agent_checks`, `personal_agent_choice_answer`, `personal_agent_compact`, `personal_agent_conversation_target`, `personal_agent_dispatch_hand`, `personal_agent_dispatch_stop`, `personal_agent_dispatches`, `personal_agent_file_delete`, `personal_agent_file_save`, `personal_agent_files`, `personal_agent_get`, `personal_agent_grades`, `personal_agent_history_rebuild`, `personal_agent_history_search`, `personal_agent_history_status`, `personal_agent_item_act`, `personal_agent_item_undo`, `personal_agent_items`, `personal_agent_keepalive`, `personal_agent_mark_seen`, `personal_agent_meet_projects`, `personal_agent_message_nudge`, `personal_agent_new_session`, `personal_agent_notice_act`, `personal_agent_notice_ignore`, `personal_agent_output_read`, `personal_agent_outputs`, `personal_agent_pr_merge`, `personal_agent_presence`, `personal_agent_profile`, `personal_agent_profile_update`, `personal_agent_resend`, `personal_agent_respond_permission`, `personal_agent_resume_auto_compact`, `personal_agent_roster_act`, `personal_agent_routine_act`, `personal_agent_routine_runs`, `personal_agent_routine_save`, `personal_agent_routines`, `personal_agent_rule_reset`, `personal_agent_rules`, `personal_agent_save`, `personal_agent_send`, `personal_agent_set_workdir`, `personal_agent_settings_patch`, `personal_agent_skill_switch`, `personal_agent_starter`, `personal_agent_stats`, `personal_agent_stop_all`, `personal_agent_thread`, `personal_agent_timeline`, `personal_agent_timeline_rows`, `personal_agent_timeline_updated_since`, `personal_agent_today`, `personal_agent_turn_steps`, `personal_agent_work_retry`

## `acp` (70)

`acp_add_registry_agent`, `acp_answer_plan_approval`, `acp_answer_question`, `acp_antigravity_login_cancel`, `acp_antigravity_login_finish`, `acp_antigravity_login_start`, `acp_antigravity_sign_out`, `acp_cancel`, `acp_clear_binary_cache`, `acp_connect`, `acp_current_platform`, `acp_cursor_auth_status`, `acp_cursor_list_models`, `acp_delete_agent_skill`, `acp_delete_custom_agent`, `acp_describe_agent_options`, `acp_detect_agent_local_version`, `acp_disconnect`, `acp_download_agent_binary`, `acp_env_diagnostics`, `acp_fetch_agent_latest_release`, `acp_fetch_registry_catalog`, `acp_find_connection_for_conversation`, `acp_fork`, `acp_get_agent_status`, `acp_get_session_snapshot`, `acp_get_session_snapshot_by_conversation`, `acp_goal_control`, `acp_install_pi_binary`, `acp_install_uv_tool`, `acp_list_agent_runtime_skills`, `acp_list_agent_skills`, `acp_list_agents`, `acp_list_connections`, `acp_list_custom_agents`, `acp_list_pi_model_capabilities`, `acp_load_deepseek_model_catalog`, `acp_load_deepseek_provider_routes`, `acp_load_pi_config`, `acp_pi_acknowledge_project_trust`, `acp_pi_list_trust_entries`, `acp_pi_project_trust_state`, `acp_pi_set_project_trust`, `acp_preflight`, `acp_prepare_npx_agent`, `acp_prompt`, `acp_qoder_auth_status`, `acp_read_agent_skill`, `acp_reorder_agents`, `acp_respond_permission`, `acp_save_agent_skill`, `acp_save_custom_agent`, `acp_set_composer_mode`, `acp_set_config_option`, `acp_set_mode`, `acp_stop_async_task`, `acp_touch_connection`, `acp_uninstall_agent`, `acp_uninstall_pi_binary`, `acp_update_agent_config`, `acp_update_agent_env`, `acp_update_agent_preferences`, `acp_update_claude_model_picker`, `acp_update_deepseek_model_catalog`, `acp_update_deepseek_provider_routes`, `acp_update_hermes_config`, `acp_update_kimi_code_config`, `acp_update_pi_config`, `acp_update_system_agent`, `acp_validate_pi_command`

## `git` (53)

`git_abort_operation`, `git_add_files`, `git_add_remote`, `git_checkout`, `git_commit`, `git_commit_branches`, `git_commit_files`, `git_conflict_file_versions`, `git_continue_operation`, `git_current_user`, `git_delete_branch`, `git_delete_remote_branch`, `git_diff`, `git_diff_with_branch`, `git_fetch`, `git_fetch_remote`, `git_generate_commit_message`, `git_generate_commit_message_cancel`, `git_has_merge_head`, `git_init`, `git_is_tracked`, `git_list_all_branches`, `git_list_branches`, `git_list_conflicts`, `git_list_remotes`, `git_log`, `git_merge`, `git_new_branch`, `git_pull`, `git_push`, `git_push_info`, `git_rebase`, `git_remove_remote`, `git_remove_worktree`, `git_reset`, `git_resolve_conflict`, `git_rollback_file`, `git_search_authors`, `git_set_remote_url`, `git_show_diff`, `git_show_file`, `git_show_file_base64`, `git_start_pull_merge`, `git_stash_apply`, `git_stash_clear`, `git_stash_drop`, `git_stash_list`, `git_stash_pop`, `git_stash_push`, `git_stash_show`, `git_status`, `git_update_branch`, `git_worktree_add`

## `browser` (43)

`browser_agent_act`, `browser_agent_capture`, `browser_agent_console`, `browser_agent_eval`, `browser_agent_grant`, `browser_agent_snapshot`, `browser_answer_open_request`, `browser_bridge_close`, `browser_bridge_open`, `browser_bridge_status`, `browser_capabilities`, `browser_clear_data`, `browser_clear_downloads`, `browser_close`, `browser_doc_open`, `browser_doc_set_mode`, `browser_doc_state`, `browser_eval_decide`, `browser_find`, `browser_freeze_frame`, `browser_get_state`, `browser_go_back`, `browser_go_forward`, `browser_list_downloads`, `browser_list_services`, `browser_list_tabs`, `browser_navigate`, `browser_open_devtools`, `browser_open_tab`, `browser_page_capture`, `browser_page_console`, `browser_pick_cancel`, `browser_pick_element`, `browser_reload`, `browser_remove_profile`, `browser_reveal_download`, `browser_set_blank_page_theme`, `browser_set_bounds`, `browser_set_host_rules`, `browser_set_sign_in_user_agent`, `browser_set_visible`, `browser_set_window_viewport`, `browser_stop`

## `get` (40)

`get_account_token`, `get_available_terminal_shells`, `get_browser_tools_settings`, `get_chat_authoring_settings`, `get_chat_channel_has_token`, `get_chat_channel_status`, `get_chat_command_prefix`, `get_chat_event_filter`, `get_chat_event_top_level_only`, `get_chat_event_webhooks`, `get_chat_message_language`, `get_codeg_mcp_service_status`, `get_commit_message_settings`, `get_computer_tools_settings`, `get_conversation`, `get_conversation_branch_tag`, `get_delegation_settings`, `get_feedback_settings`, `get_file_tree`, `get_folder`, `get_folder_conversation`, `get_folder_conversation_outline`, `get_folder_conversation_turns`, `get_git_branch`, `get_git_head`, `get_git_settings`, `get_github_accounts`, `get_home_directory`, `get_log_settings`, `get_question_settings`, `get_recent_logs`, `get_session_info_settings`, `get_sidebar_data`, `get_stats`, `get_system_language_settings`, `get_system_proxy_settings`, `get_system_terminal_settings`, `get_web_server_status`, `get_web_service_config`, `get_workspace_snapshot`

## `work` (38)

`work_task_archive`, `work_task_attention_count`, `work_task_cancel`, `work_task_changed_files`, `work_task_cleanup`, `work_task_complete`, `work_task_create`, `work_task_create_from_forge`, `work_task_create_from_forge_issues`, `work_task_defer`, `work_task_delete`, `work_task_deliver_pr`, `work_task_diff`, `work_task_events`, `work_task_get`, `work_task_list`, `work_task_lookup_by_source`, `work_task_merge`, `work_task_merge_unqueue`, `work_task_reorder`, `work_task_requeue`, `work_task_retry`, `work_task_return`, `work_task_schedule`, `work_task_set_writeback`, `work_task_settings_delete`, `work_task_settings_effective`, `work_task_settings_get`, `work_task_settings_get_own`, `work_task_settings_set`, `work_task_start`, `work_task_start_all`, `work_task_stop_background_wait`, `work_task_template_delete`, `work_task_template_list`, `work_task_template_save`, `work_task_uncommitted_files`, `work_task_update`

## `harness` (27)

`harness_blob`, `harness_check_updates`, `harness_config`, `harness_installed`, `harness_item`, `harness_list`, `harness_mcp_install`, `harness_mcp_plan`, `harness_mcp_uninstall`, `harness_plugin_hook_trust`, `harness_plugin_install`, `harness_plugin_plan`, `harness_plugin_plan_update`, `harness_plugin_repair`, `harness_plugin_set_enabled`, `harness_plugin_set_host`, `harness_plugin_uninstall`, `harness_plugin_update`, `harness_prompt`, `harness_readme`, `harness_releases`, `harness_skill_install`, `harness_skill_plan`, `harness_skill_uninstall`, `harness_status`, `harness_updates`, `harness_versions`

## `forge` (22)

`forge_approve_workflows`, `forge_auto_scan_now`, `forge_auto_status`, `forge_change_detail`, `forge_change_files`, `forge_check_summaries`, `forge_create_comment`, `forge_create_issue`, `forge_identity`, `forge_image`, `forge_issue_detail`, `forge_list_comments`, `forge_list_issues`, `forge_list_labels`, `forge_merge_change`, `forge_merge_options`, `forge_read_image`, `forge_set_item_state`, `forge_settings_get`, `forge_settings_set`, `forge_tab_count`, `forge_webhook`

## `list` (22)

`list_all_conversations`, `list_all_folder_details`, `list_ask_conversations`, `list_chat_channel_messages`, `list_chat_channels`, `list_check_conversations`, `list_child_conversations`, `list_conversation_tags`, `list_conversations`, `list_directory_entries`, `list_directory_with_files`, `list_folder_commands`, `list_folder_groups`, `list_folder_links`, `list_folders`, `list_log_files`, `list_model_providers`, `list_open_folder_details`, `list_open_folders`, `list_opened_tabs`, `list_provider_models`, `list_workspace_files`

## `computer` (19)

`computer_available`, `computer_driver_info`, `computer_driver_install`, `computer_driver_uninstall`, `computer_indicator_fit`, `computer_list_shareable_windows`, `computer_open_permission_settings`, `computer_request_permission`, `computer_reveal_helper`, `computer_revoke_all`, `computer_share_app`, `computer_share_screen`, `computer_share_window`, `computer_share_windows`, `computer_shared_state`, `computer_status`, `computer_stop`, `computer_stop_key_status`, `computer_window_thumbnail`

## `pet` (19)

`pet_add`, `pet_celebrate`, `pet_codex_import_available`, `pet_delete`, `pet_get`, `pet_get_current_state`, `pet_get_settings`, `pet_import_codex`, `pet_list`, `pet_list_active_sessions`, `pet_list_importable_codex`, `pet_marketplace_asset`, `pet_marketplace_install`, `pet_marketplace_list`, `pet_read_spritesheet`, `pet_replace_sprite`, `pet_save_window_state`, `pet_set_active`, `pet_update_meta`

## `update` (19)

`update_chat_channel`, `update_conversation_branch_tag`, `update_conversation_pinned`, `update_conversation_status`, `update_conversation_tag`, `update_conversation_tags`, `update_conversation_title`, `update_folder_alias`, `update_folder_color`, `update_folder_command`, `update_folder_default_agent`, `update_folder_group`, `update_git_settings`, `update_github_accounts`, `update_model_provider`, `update_system_language_settings`, `update_system_proxy_settings`, `update_system_terminal_settings`, `update_web_service_config`

## `cli` (18)

`cli_access_set_enabled`, `cli_access_status`, `cli_agent_install`, `cli_agent_install_get`, `cli_agents`, `cli_assistants`, `cli_automation_run`, `cli_automation_run_get`, `cli_automations`, `cli_hello`, `cli_run_cancel`, `cli_run_events`, `cli_run_find`, `cli_run_get`, `cli_run_reserve`, `cli_run_start`, `cli_tool_install`, `cli_tool_status`

## `set` (18)

`set_browser_tools_settings`, `set_chat_authoring_settings`, `set_chat_command_prefix`, `set_chat_event_filter`, `set_chat_event_top_level_only`, `set_chat_event_webhooks`, `set_chat_message_language`, `set_codeg_mcp_tool_group`, `set_commit_message_settings`, `set_computer_tools_enabled`, `set_computer_tools_preferences`, `set_computer_tools_settings`, `set_delegation_settings`, `set_feedback_settings`, `set_folder_group`, `set_log_settings`, `set_question_settings`, `set_session_info_settings`

## `config` (16)

`config_sync_apply_rollback`, `config_sync_download_apply`, `config_sync_export_content`, `config_sync_export_file`, `config_sync_get_settings`, `config_sync_get_state`, `config_sync_import_content`, `config_sync_import_file`, `config_sync_list_rollbacks`, `config_sync_mirror_appearance`, `config_sync_peek_content`, `config_sync_peek_file`, `config_sync_peek_remote`, `config_sync_test_connection`, `config_sync_update_settings`, `config_sync_upload_now`

## `create` (15)

`create_ask_conversation`, `create_chat_channel`, `create_chat_conversation`, `create_chat_dir`, `create_conversation`, `create_conversation_tag`, `create_directory`, `create_file_tree_entry`, `create_folder_command`, `create_folder_directory`, `create_folder_group`, `create_folder_links`, `create_hyperframes_project`, `create_model_provider`, `create_shadcn_project`

## `backup` (13)

`backup_active_agents`, `backup_cancel`, `backup_create`, `backup_create_ticket`, `backup_discard_pending`, `backup_download`, `backup_list_safety_snapshots`, `backup_prepare_source`, `backup_release_source`, `backup_restore_stage`, `backup_rollback`, `backup_scan_external_conflicts`, `backup_upload`

## `open` (13)

`open_commit_window`, `open_folder`, `open_folder_by_id`, `open_folder_in_workspace`, `open_import_sessions_window`, `open_in_code`, `open_local_file`, `open_local_workspace`, `open_merge_window`, `open_push_window`, `open_settings_window`, `open_stash_window`, `open_worktree_folder`

## `canvas` (12)

`canvas_create_board`, `canvas_create_node`, `canvas_delete_board`, `canvas_delete_node`, `canvas_delete_nodes`, `canvas_detach_member`, `canvas_group_into_region`, `canvas_list_boards`, `canvas_list_nodes`, `canvas_move_nodes`, `canvas_update_board`, `canvas_update_node`

## `automation` (11)

`automation_cancel_run`, `automation_compute_next_run`, `automation_create`, `automation_delete`, `automation_get`, `automation_list`, `automation_mark_seen`, `automation_run_now`, `automation_runs`, `automation_set_enabled`, `automation_update`

## `mcp` (11)

`mcp_apply`, `mcp_get_marketplace_server_detail`, `mcp_install_from_marketplace`, `mcp_inventory`, `mcp_list_marketplaces`, `mcp_parse_snippet`, `mcp_remove_server`, `mcp_scan_local`, `mcp_search_marketplace`, `mcp_set_server_apps`, `mcp_upsert_local_server`

## `custom` (10)

`custom_apply_links`, `custom_create_skill`, `custom_delete_skills`, `custom_duplicate_skill`, `custom_import_from_agent`, `custom_import_skill`, `custom_list`, `custom_list_all_install_statuses`, `custom_read_skill`, `custom_save_skill`

## `delete` (10)

`delete_account_token`, `delete_chat_channel`, `delete_chat_channel_token`, `delete_commit_message_settings`, `delete_conversation`, `delete_conversation_tag`, `delete_file_tree_entry`, `delete_folder_command`, `delete_folder_group`, `delete_model_provider`

## `remote` (10)

`remote_cache_forge_image`, `remote_cancel_workspace_transfer`, `remote_download_workspace_dir`, `remote_download_workspace_file`, `remote_http_call`, `remote_upload_attachment`, `remote_upload_workspace_paths`, `remote_ws_send_text`, `remote_ws_subscribe`, `remote_ws_unsubscribe`

## `codex` (9)

`codex_bundled_catalog`, `codex_catalog_plan_preview`, `codex_endpoint_catalog_cached`, `codex_endpoint_catalog_published`, `codex_endpoint_catalog_status`, `codex_fetch_endpoint_catalog`, `codex_poll_device_code`, `codex_refresh_endpoint_catalog`, `codex_request_device_code`

## `officecli` (9)

`officecli_detect`, `officecli_install`, `officecli_list_skills`, `officecli_render_html`, `officecli_skill_apply_links`, `officecli_skill_list_all_install_statuses`, `officecli_skill_read_content`, `officecli_sync_skills`, `officecli_uninstall`

## `srn` (8)

`srn_account`, `srn_asset`, `srn_cancel_sign_in`, `srn_check_online`, `srn_open_manage_connections`, `srn_reopen_sign_in`, `srn_sign_in`, `srn_sign_out`

## `opencode` (7)

`opencode_add_plugin`, `opencode_connect_key`, `opencode_disconnect_provider`, `opencode_list_integrations`, `opencode_list_plugins`, `opencode_provider_catalog`, `opencode_remove_plugin`

## `skills` (7)

`skills_adopt`, `skills_apply_links`, `skills_backup_delete`, `skills_backup_restore`, `skills_backups`, `skills_inventory`, `skills_repair_link`

## `background` (6)

`background_clear`, `background_market_asset`, `background_market_download`, `background_market_search`, `background_read`, `background_set`

## `read` (6)

`read_file_base64`, `read_file_for_edit`, `read_file_preview`, `read_local_file_for_upload`, `read_log_file`, `read_workspace_file_base64`

## `terminal` (6)

`terminal_kill`, `terminal_list`, `terminal_resize`, `terminal_snapshot`, `terminal_spawn`, `terminal_write`

## `experts` (5)

`experts_apply_links`, `experts_list`, `experts_list_all_install_statuses`, `experts_open_central_dir`, `experts_read_content`

## `quick` (5)

`quick_messages_create`, `quick_messages_delete`, `quick_messages_list`, `quick_messages_reorder`, `quick_messages_update`

## `save` (5)

`save_account_token`, `save_chat_channel_token`, `save_file_content`, `save_file_copy`, `save_opened_tabs`

## `generative` (4)

`generative_ui_apply_links`, `generative_ui_list_all_install_statuses`, `generative_ui_read_content`, `generative_ui_skill_info`

## `science` (4)

`science_apply_links`, `science_list`, `science_list_all_install_statuses`, `science_read_content`

## `start` (4)

`start_codeg_mcp_service`, `start_office_watch`, `start_web_server`, `start_workspace_state_stream`

## `token` (4)

`token_usage_facets`, `token_usage_report`, `token_usage_status`, `token_usage_sync`

## `validate` (4)

`validate_cnb_token`, `validate_gitea_token`, `validate_github_token`, `validate_gitlab_token`

## `detect` (3)

`detect_git`, `detect_hyperframes_skills`, `detect_package_manager`

## `remove` (3)

`remove_folder_from_history`, `remove_folder_from_workspace`, `remove_folder_link`

## `stop` (3)

`stop_office_watch`, `stop_web_server`, `stop_workspace_state_stream`

## `app` (2)

`app_update_state`, `app_update_status`

## `download` (2)

`download_workspace_dir`, `download_workspace_file`

## `import` (2)

`import_local_conversations`, `import_selected_sessions`

## `move` (2)

`move_conversations`, `move_file_tree_entry`

## `probe` (2)

`probe_terminal_shell_path`, `probe_web_service_port`

## `rename` (2)

`rename_file_tree_entry`, `rename_folder_link`

## `reorder` (2)

`reorder_conversation_tags`, `reorder_folder_commands`

## `search` (2)

`search`, `search_workspace_files`

## `test` (2)

`test_chat_channel`, `test_git_path`

## `upload` (2)

`upload_attachment`, `upload_workspace_file`

## `weixin` (2)

`weixin_check_qrcode`, `weixin_get_qrcode`

## `workspace` (2)

`workspace_download`, `workspace_download_ticket`

## `` (1)

`__codeg_bridge`

## `acme` (1)

`acme`

## `add` (1)

`add_folder_to_history`

## `apply` (1)

`apply_sidebar_layout`

## `assistant` (1)

`assistant_list`

## `blind` (1)

`blind`

## `bootstrap` (1)

`bootstrap_folder_commands_from_package_json`

## `bucket` (1)

`bucket`

## `cancel` (1)

`cancel_workspace_file_search`

## `certs` (1)

`certs`

## `check` (1)

`check_app_update`

## `clone` (1)

`clone_repository`

## `conflict` (1)

`conflict`

## `connect` (1)

`connect_chat_channel`

## `debug` (1)

`debug`

## `detach` (1)

`detach_ask_conversation`

## `detail` (1)

`detail`

## `disconnect` (1)

`disconnect_chat_channel`

## `folder` (1)

`folder_forge_remote`

## `gitlab` (1)

`gitlab`

## `half` (1)

`half`

## `huge` (1)

`huge`

## `install` (1)

`install_hyperframes_skills`

## `legacy` (1)

`legacy`

## `limited` (1)

`limited`

## `load` (1)

`load_folder_history`

## `nopipe` (1)

`nopipe`

## `notification` (1)

`notification_prefs_sync`

## `perform` (1)

`perform_app_update`

## `prepare` (1)

`prepare_workspace_file_search`

## `preview` (1)

`preview_folder_links`

## `renew` (1)

`renew_office_watch`

## `repair` (1)

`repair_folder_link`

## `resolve` (1)

`resolve_worktree_folder`

## `restart` (1)

`restart_app`

## `rollback` (1)

`rollback_app`

## `scan` (1)

`scan_importable_sessions`

## `submit` (1)

`submit_session_feedback`

## `take` (1)

`take_workspace_restore_failures`

## `u` (1)

`u`

## `user` (1)

`user`

