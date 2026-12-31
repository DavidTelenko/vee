use crate::editor::*;

impl Editor {
    /// Overrides the active buffer's filetype/language (`:set ft=<lang>` / `:setf <lang>`),
    /// reinitializing Tree-sitter syntax highlighting and attaching LSP if configured.
    pub fn set_active_filetype(&mut self, raw: &str) {
        let id = self.active_buffer;
        self.syntax_states.remove(&id);
        self.highlight_cache.remove(&id);
        if let Some(buf) = self.buffers.get_mut(&id) {
            buf.highlights.clear();
            buf.diff_lines.clear();
            buf.diff_emphasis.clear();
        }
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            if let Some(buf) = self.buffers.get_mut(&id) {
                buf.language = None;
            }
            self.status_message = "filetype=".into();
            return;
        }
        let lang = normalize_filetype(trimmed);
        if let Some(buf) = self.buffers.get_mut(&id) {
            buf.language = Some(lang.clone());
        }
        self.init_syntax_for_buffer(id);
        self.ensure_lsp_for_buffer(id);
        self.status_message = format!("filetype={lang}");
    }

    pub fn init_syntax_for_buffer(&mut self, id: BufferId) {
        let Some(buf) = self.buffers.get_mut(&id) else {
            return;
        };
        let Some(lang) = buf.language.clone() else {
            return;
        };
        if lang == "diff" {
            self.refresh_git_buffer_highlights(id);
            self.highlight_cache.remove(&id);
            return;
        }
        // Synchronous parse for small/medium files (<= 2,000 lines);
        // non-blocking background parse for huge files so first-frame startup stays instant!
        if buf.line_count() <= 2_000 {
            if let Ok(mut state) = SyntaxState::new(&lang, &self.syntax_registry) {
                state.parse_full(&buf.rope);
                let end_line = 80.min(buf.rope.len_lines());
                let end_byte = if end_line < buf.rope.len_lines() {
                    buf.rope.line_to_byte(end_line)
                } else {
                    buf.rope.len_bytes()
                };
                buf.highlights =
                    state.highlights_in_range(&buf.rope, &self.syntax_registry, 0..end_byte);
                self.syntax_states.insert(id, state);
                self.highlight_cache.remove(&id);
            }
        } else {
            let rope_clone = buf.rope.clone();
            let reg = self.syntax_registry.clone();
            let tx = self.syntax_ready_tx.clone();
            tokio::task::spawn_blocking(move || {
                if let Ok(mut state) = SyntaxState::new(&lang, &reg) {
                    state.parse_full(&rope_clone);
                    let _ = tx.send((id, state));
                }
            });
        }
    }

    pub(crate) fn build_treesitter_picker_items(&self, specs: &[ParserSpec]) -> Vec<PickerItem> {
        let parser_dir = vee_syntax::default_parser_install_dir();
        let query_dir = vee_syntax::default_query_install_dir();
        specs
            .iter()
            .map(|spec| {
                let installed_path = self.syntax_registry.installed_parser_path(&spec.name);
                let is_installed = installed_path.is_some();
                let is_installing = self.ts_installing.contains(&spec.name);
                let display = if is_installing {
                    format!("⟳ {} [installing...]", spec.name)
                } else if is_installed {
                    format!("✓ {} [installed]", spec.name)
                } else {
                    format!("  {}", spec.name)
                };
                let mut preview = vec![
                    format!("Language:  {}", spec.name),
                    format!(
                        "Status:    {}",
                        if is_installing {
                            "Installing..."
                        } else if is_installed {
                            "Installed"
                        } else {
                            "Not installed (Enter to install)"
                        }
                    ),
                    format!("Repo:      {}", spec.url),
                ];
                if let Some(rev) = &spec.revision {
                    preview.push(format!("Revision:  {rev}"));
                } else if let Some(branch) = &spec.branch {
                    preview.push(format!("Branch:    {branch}"));
                }
                if let Some(loc) = &spec.location {
                    preview.push(format!("Subdir:    {loc}"));
                }
                if let Some(p) = installed_path {
                    preview.push(format!("Parser:    {}", p.display()));
                } else if let Some(pd) = &parser_dir {
                    preview.push(format!("Install:   {}", pd.display()));
                }
                if let Some(qd) = &query_dir {
                    let lang_q = qd.join(&spec.name);
                    if lang_q.is_dir() {
                        preview.push(format!("Queries:   {}", lang_q.display()));
                    }
                }
                preview.push(String::new());
                preview.push("Keybindings:".into());
                preview.push("  <CR>   Install & compile parser + queries".into());
                preview.push("  <C-d>  Uninstall parser + queries".into());

                PickerItem {
                    display,
                    path: None,
                    relative_path: Some(spec.name.clone()),
                    line: None,
                    col: None,
                    line_content: None,
                    match_ranges: Vec::new(),
                    buffer_id: None,
                    preview_override: Some(preview),
                    git_status: None,
                    frecency: None,
                    is_binary: false,
                }
            })
            .collect()
    }

    pub(crate) fn execute_treesitter_ex_command(&mut self, arg: &str) {
        let mut parts = arg.split_whitespace();
        match parts.next() {
            None => self.open_treesitter_picker(),
            Some("install") => {
                let langs: Vec<&str> = parts.collect();
                if langs.is_empty() {
                    self.open_treesitter_picker();
                } else {
                    for lang in langs {
                        self.install_treesitter_language(lang);
                    }
                }
            }
            Some("uninstall") | Some("remove") => {
                let langs: Vec<&str> = parts.collect();
                if langs.is_empty() {
                    self.open_treesitter_picker();
                } else {
                    for lang in langs {
                        self.uninstall_treesitter_language(lang);
                    }
                }
            }
            Some("update") | Some("refresh") => {
                self.refresh_treesitter_catalog(false);
            }
            Some(lang) => {
                self.install_treesitter_language(lang);
            }
        }
    }

    pub fn open_treesitter_picker(&mut self) {
        if self.ts_catalog.is_none()
            && let Some(cache_dir) = vee_syntax::default_cache_dir()
            && let Some(cached) = vee_syntax::manager::load_cached_catalog(&cache_dir)
        {
            self.ts_catalog = Some(cached);
        }
        self.open_finder(PickerKind::TreeSitter);
        if self.ts_catalog.is_none() {
            self.refresh_treesitter_catalog(true);
        }
    }

    pub(crate) fn refresh_treesitter_catalog(&mut self, open_picker_if_active: bool) {
        if self.ts_catalog_loading {
            return;
        }
        let Some(cache_dir) = vee_syntax::default_cache_dir() else {
            self.upsert_notification(
                Some("ts:catalog".into()),
                "Tree-sitter",
                "Could not determine OS cache directory",
                NotificationLevel::Error,
                Some(std::time::Duration::from_secs(5)),
            );
            return;
        };
        self.ts_catalog_loading = true;
        self.upsert_notification(
            Some("ts:catalog".into()),
            "Tree-sitter",
            "Fetching language catalog...",
            NotificationLevel::Progress,
            None,
        );
        let repo = self.config.treesitter.queries_repo.clone();
        let branch = self.config.treesitter.queries_branch.clone();
        let tx = self.ts_event_tx.clone();
        tokio::task::spawn_blocking(move || {
            match vee_syntax::manager::fetch_and_cache_catalog(&cache_dir, &repo, &branch) {
                Ok(specs) => {
                    let _ = tx.send(TreeSitterAsyncEvent::CatalogLoaded {
                        specs,
                        open_picker_if_active,
                    });
                }
                Err(e) => {
                    let _ = tx.send(TreeSitterAsyncEvent::CatalogFailed(e.to_string()));
                }
            }
        });
    }

    /// Checks `[treesitter].ensure_installed` and queues background installation for any language whose
    /// compiled parser is not yet present in `parser_dirs` (or `vee`'s default parser dir).
    pub fn ensure_configured_treesitter_languages(&mut self) -> Vec<String> {
        let missing = self.config.treesitter.missing_languages();
        if missing.is_empty() {
            return Vec::new();
        }
        for lang in &missing {
            self.install_treesitter_language(lang);
        }
        missing
    }

    pub fn install_treesitter_language(&mut self, lang: &str) {
        let lang = lang.trim().to_string();
        if lang.is_empty() {
            return;
        }
        if self.ts_installing.contains(&lang) {
            self.upsert_notification(
                Some(format!("ts:{lang}")),
                "Tree-sitter",
                format!("{lang} is already installing..."),
                NotificationLevel::Info,
                Some(std::time::Duration::from_secs(3)),
            );
            return;
        }
        let (Some(parser_dir), Some(query_dir), Some(cache_dir)) = (
            vee_syntax::default_parser_install_dir(),
            vee_syntax::default_query_install_dir(),
            vee_syntax::default_cache_dir(),
        ) else {
            self.upsert_notification(
                Some(format!("ts:{lang}")),
                "Tree-sitter",
                "Could not determine OS data/cache directory",
                NotificationLevel::Error,
                Some(std::time::Duration::from_secs(5)),
            );
            return;
        };

        let cached_spec = self
            .ts_catalog
            .as_ref()
            .and_then(|specs| specs.iter().find(|s| s.name == lang).cloned())
            .or_else(|| {
                vee_syntax::manager::load_cached_catalog(&cache_dir)
                    .and_then(|specs| specs.into_iter().find(|s| s.name == lang))
            });

        self.ts_installing.insert(lang.clone());
        self.upsert_notification(
            Some(format!("ts:{lang}")),
            "Tree-sitter",
            format!("Installing {lang}..."),
            NotificationLevel::Progress,
            None,
        );
        self.status_message = format!("Tree-sitter: installing {lang}...");

        let repo = self.config.treesitter.queries_repo.clone();
        let branch = self.config.treesitter.queries_branch.clone();
        let tx = self.ts_event_tx.clone();

        tokio::task::spawn_blocking(move || {
            let spec = match cached_spec {
                Some(s) => s,
                None => {
                    let _ = tx.send(TreeSitterAsyncEvent::Install(InstallEvent::Progress {
                        lang: lang.clone(),
                        stage: "Fetching language catalog...".into(),
                    }));
                    match vee_syntax::manager::load_or_fetch_catalog(&cache_dir, &repo, &branch) {
                        Ok(specs) => match specs.into_iter().find(|s| s.name == lang) {
                            Some(s) => s,
                            None => {
                                let _ =
                                    tx.send(TreeSitterAsyncEvent::Install(InstallEvent::Failed {
                                        lang: lang.clone(),
                                        error: format!("unknown language '{lang}' in catalog"),
                                    }));
                                return;
                            }
                        },
                        Err(e) => {
                            let _ = tx.send(TreeSitterAsyncEvent::Install(InstallEvent::Failed {
                                lang: lang.clone(),
                                error: e.to_string(),
                            }));
                            return;
                        }
                    }
                }
            };

            let res = vee_syntax::manager::install_language(
                &spec,
                &parser_dir,
                &query_dir,
                &cache_dir,
                &repo,
                &branch,
                |ev| {
                    let _ = tx.send(TreeSitterAsyncEvent::Install(ev));
                },
            );
            if let Err(e) = res {
                let _ = tx.send(TreeSitterAsyncEvent::Install(InstallEvent::Failed {
                    lang,
                    error: e.to_string(),
                }));
            }
        });
    }

    pub fn uninstall_treesitter_language(&mut self, lang: &str) {
        let lang = lang.trim();
        let (Some(parser_dir), Some(query_dir)) = (
            vee_syntax::default_parser_install_dir(),
            vee_syntax::default_query_install_dir(),
        ) else {
            return;
        };
        match vee_syntax::manager::uninstall_language(lang, &parser_dir, &query_dir) {
            Ok(removed) => {
                self.syntax_registry.disable_and_unload(lang);
                let matching_ids: Vec<BufferId> = self
                    .buffers
                    .iter()
                    .filter(|(_, b)| b.language.as_deref() == Some(lang))
                    .map(|(&id, _)| id)
                    .collect();
                for id in matching_ids {
                    self.syntax_states.remove(&id);
                    self.highlight_cache.remove(&id);
                    if let Some(b) = self.buffers.get_mut(&id) {
                        b.highlights.clear();
                    }
                }
                let msg = if removed {
                    format!("{lang} uninstalled")
                } else {
                    format!("{lang} was not installed in vee data dir")
                };
                self.status_message = format!("Tree-sitter: {msg}");
                self.upsert_notification(
                    Some(format!("ts:{lang}")),
                    "Tree-sitter",
                    msg,
                    NotificationLevel::Info,
                    Some(std::time::Duration::from_secs(3)),
                );
            }
            Err(e) => {
                self.upsert_notification(
                    Some(format!("ts:{lang}")),
                    "Tree-sitter",
                    format!("Uninstall {lang} failed: {e}"),
                    NotificationLevel::Error,
                    Some(std::time::Duration::from_secs(5)),
                );
            }
        }
    }

    pub(crate) fn reload_syntax_for_language(&mut self, lang: &str) -> usize {
        self.syntax_registry.enable_and_reload(lang);
        let matching_ids: Vec<BufferId> = self
            .buffers
            .iter()
            .filter(|(_, b)| b.language.as_deref() == Some(lang))
            .map(|(&id, _)| id)
            .collect();
        let mut parsed_count = 0usize;
        for id in matching_ids {
            if let Ok(mut state) = SyntaxState::new(lang, &self.syntax_registry)
                && let Some(buf) = self.buffers.get_mut(&id)
            {
                state.parse_full(&buf.rope);
                buf.highlights = state.highlights(&buf.rope, &self.syntax_registry);
                self.syntax_states.insert(id, state);
                self.highlight_cache.remove(&id);
                parsed_count += 1;
            }
        }
        parsed_count
    }

    pub(crate) fn poll_treesitter_events(&mut self) -> bool {
        let mut changed = false;
        while let Ok(ev) = self.ts_event_rx.try_recv() {
            changed = true;
            match ev {
                TreeSitterAsyncEvent::CatalogLoaded {
                    specs,
                    open_picker_if_active,
                } => {
                    let count = specs.len();
                    self.ts_catalog_loading = false;
                    self.ts_catalog = Some(specs.clone());
                    if open_picker_if_active
                        && self
                            .finder
                            .as_ref()
                            .is_some_and(|f| f.kind == PickerKind::TreeSitter)
                    {
                        let items = self.build_treesitter_picker_items(&specs);
                        if let Some(sess) = &mut self.finder {
                            sess.all_items = items;
                        }
                        self.update_finder_results();
                    }
                    self.upsert_notification(
                        Some("ts:catalog".into()),
                        "Tree-sitter",
                        format!("Loaded {count} languages"),
                        NotificationLevel::Success,
                        Some(std::time::Duration::from_millis(2500)),
                    );
                }
                TreeSitterAsyncEvent::CatalogFailed(err) => {
                    self.ts_catalog_loading = false;
                    self.upsert_notification(
                        Some("ts:catalog".into()),
                        "Tree-sitter",
                        format!("Catalog fetch failed: {err}"),
                        NotificationLevel::Error,
                        Some(std::time::Duration::from_secs(6)),
                    );
                }
                TreeSitterAsyncEvent::Install(InstallEvent::Progress { lang, stage }) => {
                    self.upsert_notification(
                        Some(format!("ts:{lang}")),
                        "Tree-sitter",
                        format!("{lang}: {stage}"),
                        NotificationLevel::Progress,
                        None,
                    );
                }
                TreeSitterAsyncEvent::Install(InstallEvent::Completed {
                    lang,
                    parser_path: _,
                    query_files,
                }) => {
                    self.ts_installing.remove(&lang);
                    let parsed = self.reload_syntax_for_language(&lang);
                    let msg = if parsed > 0 {
                        format!(
                            "{lang} installed & parsed ({query_files} queries, {parsed} buffer(s))"
                        )
                    } else {
                        format!("{lang} installed & ready ({query_files} queries)")
                    };
                    self.status_message = format!("Tree-sitter: {msg}");
                    self.upsert_notification(
                        Some(format!("ts:{lang}")),
                        "Tree-sitter",
                        msg,
                        NotificationLevel::Success,
                        Some(std::time::Duration::from_secs(4)),
                    );
                }
                TreeSitterAsyncEvent::Install(InstallEvent::Failed { lang, error }) => {
                    self.ts_installing.remove(&lang);
                    self.status_message = format!("Tree-sitter: {lang} failed: {error}");
                    self.upsert_notification(
                        Some(format!("ts:{lang}")),
                        "Tree-sitter",
                        format!("{lang} failed: {error}"),
                        NotificationLevel::Error,
                        Some(std::time::Duration::from_secs(6)),
                    );
                }
            }
        }
        changed
    }

    // ========================================================================
    // Standalone CSpell Dictionary Manager (`:spell`)
    // ========================================================================

    pub(crate) fn build_spell_picker_items(&self, specs: &[DictSpec]) -> Vec<PickerItem> {
        let install_dir = self.config.spell.effective_install_dir();
        let search_dirs = self.config.spell.effective_search_dirs();
        let installed = vee_spell::discover_installed_dictionaries(&search_dirs);

        specs
            .iter()
            .filter(|spec| {
                if !self.spell_picker_uninstall_mode {
                    return true;
                }
                let norm = vee_spell::manager::normalize_dict_id(&spec.name);
                installed
                    .iter()
                    .any(|d| vee_spell::manager::normalize_dict_id(&d.name) == norm)
            })
            .map(|spec| {
                let norm = vee_spell::manager::normalize_dict_id(&spec.name);
                let found = installed
                    .iter()
                    .find(|d| vee_spell::manager::normalize_dict_id(&d.name) == norm);
                let is_installed = found.is_some();
                let is_installing = self.spell_installing.contains(&spec.name);
                let display = if is_installing {
                    format!("⟳ {} [installing...]", spec.name)
                } else if is_installed {
                    format!("✓ {} [installed]", spec.name)
                } else {
                    format!("  {}", spec.name)
                };
                let mut preview = vec![
                    format!("Dictionary: {}", spec.name),
                    format!(
                        "Status:     {}",
                        if is_installing {
                            "Installing..."
                        } else if is_installed {
                            "Installed"
                        } else {
                            "Not installed (Enter to install)"
                        }
                    ),
                    format!("Repo:       {}", self.config.spell.dicts_repo),
                ];
                if let Some(desc) = found
                    .and_then(|d| d.description.as_deref())
                    .or(spec.description.as_deref())
                {
                    preview.push(format!("Info:       {desc}"));
                }
                if let Some(d) = found {
                    preview.push(format!("Path:       {}", d.root_dir.display()));
                    preview.push(format!("Files:      {}", d.files.len()));
                } else if let Some(id) = &install_dir {
                    preview.push(format!("Install:    {}", id.display()));
                }
                preview.push(String::new());
                preview.push("Keybindings:".into());
                if self.spell_picker_uninstall_mode {
                    preview.push("  <CR>   Uninstall dictionary".into());
                    preview.push("  <C-d>  Uninstall dictionary".into());
                } else {
                    preview.push("  <CR>   Download & install CSpell dictionary".into());
                    preview.push("  <C-d>  Uninstall dictionary".into());
                }

                PickerItem {
                    display,
                    path: None,
                    relative_path: Some(spec.name.clone()),
                    line: None,
                    col: None,
                    line_content: None,
                    match_ranges: Vec::new(),
                    buffer_id: None,
                    preview_override: Some(preview),
                    git_status: None,
                    frecency: None,
                    is_binary: false,
                }
            })
            .collect()
    }

    pub(crate) fn execute_spell_ex_command(&mut self, arg: &str) {
        let mut parts = arg.split_whitespace();
        match parts.next() {
            None => self.open_spell_picker(false),
            Some("install") => {
                let dicts: Vec<&str> = parts.collect();
                if dicts.is_empty() {
                    self.open_spell_picker(false);
                } else {
                    for dict in dicts {
                        self.install_spell_dictionary(dict);
                    }
                }
            }
            Some("uninstall") | Some("remove") => {
                let dicts: Vec<&str> = parts.collect();
                if dicts.is_empty() {
                    self.open_spell_picker(true);
                } else {
                    for dict in dicts {
                        self.uninstall_spell_dictionary(dict);
                    }
                }
            }
            Some("update") | Some("refresh") => {
                self.refresh_spell_catalog(false);
            }
            Some(dict) => {
                self.install_spell_dictionary(dict);
            }
        }
    }

    pub fn open_spell_picker(&mut self, uninstall_mode: bool) {
        self.spell_picker_uninstall_mode = uninstall_mode;
        if self.spell_catalog.is_none() {
            if let Some(cache_dir) = vee_spell::default_cache_dir()
                && let Some(cached) = vee_spell::load_cached_catalog(&cache_dir)
            {
                self.spell_catalog = Some(cached);
            } else if uninstall_mode {
                let installed = vee_spell::discover_installed_dictionaries(
                    &self.config.spell.effective_search_dirs(),
                );
                self.spell_catalog = Some(
                    installed
                        .into_iter()
                        .map(|d| DictSpec {
                            name: d.name,
                            description: d.description,
                        })
                        .collect(),
                );
            }
        }
        self.open_finder(PickerKind::Spell);
        if !uninstall_mode && self.spell_catalog.is_none() {
            self.refresh_spell_catalog(true);
        }
    }

    pub(crate) fn refresh_spell_catalog(&mut self, open_picker_if_active: bool) {
        if self.spell_catalog_loading {
            return;
        }
        let Some(cache_dir) = vee_spell::default_cache_dir() else {
            self.upsert_notification(
                Some("spell:catalog".into()),
                "Spell",
                "Could not determine OS cache directory",
                NotificationLevel::Error,
                Some(std::time::Duration::from_secs(5)),
            );
            return;
        };
        self.spell_catalog_loading = true;
        self.upsert_notification(
            Some("spell:catalog".into()),
            "Spell",
            "Fetching CSpell dictionary catalog...",
            NotificationLevel::Progress,
            None,
        );
        let repo = self.config.spell.dicts_repo.clone();
        let branch = self.config.spell.dicts_branch.clone();
        let tx = self.spell_event_tx.clone();
        tokio::task::spawn_blocking(move || {
            match vee_spell::fetch_and_cache_catalog(&cache_dir, &repo, &branch) {
                Ok(specs) => {
                    let _ = tx.send(SpellAsyncEvent::CatalogLoaded {
                        specs,
                        open_picker_if_active,
                    });
                }
                Err(e) => {
                    vee_spell::log_error(format!("catalog fetch failed: {e:#}"));
                    let _ = tx.send(SpellAsyncEvent::CatalogFailed(format!("{e:#}")));
                }
            }
        });
    }

    /// Checks starter-pack and `[spell].ensure_installed` dictionaries and queues background
    /// installation for any that are not yet present in `dict_dir` / `dict_dirs`.
    pub fn ensure_configured_spell_dictionaries(&mut self) -> Vec<String> {
        let missing = self.config.spell.missing_dictionaries_to_install();
        if missing.is_empty() {
            return Vec::new();
        }
        for name in &missing {
            self.install_spell_dictionary(name);
        }
        missing
    }

    pub fn install_spell_dictionary(&mut self, dict: &str) {
        let dict = dict.trim().to_string();
        if dict.is_empty() {
            return;
        }
        if dict.eq_ignore_ascii_case("default") {
            for name in vee_spell::DEFAULT_BUNDLE_DICTS {
                self.install_spell_dictionary(name);
            }
            return;
        }
        if self.spell_installing.contains(&dict) {
            self.upsert_notification(
                Some(format!("spell:{dict}")),
                "Spell",
                format!("{dict} is already installing..."),
                NotificationLevel::Info,
                Some(std::time::Duration::from_secs(3)),
            );
            return;
        }
        let Some(install_dir) = self.config.spell.effective_install_dir() else {
            self.upsert_notification(
                Some(format!("spell:{dict}")),
                "Spell",
                "Could not determine dictionary install directory",
                NotificationLevel::Error,
                Some(std::time::Duration::from_secs(5)),
            );
            return;
        };

        self.spell_installing.insert(dict.clone());
        self.upsert_notification(
            Some(format!("spell:{dict}")),
            "Spell",
            format!("Installing {dict}..."),
            NotificationLevel::Progress,
            None,
        );
        self.status_message = format!("Spell: installing {dict}...");

        let repo = self.config.spell.dicts_repo.clone();
        let branch = self.config.spell.dicts_branch.clone();
        let tx = self.spell_event_tx.clone();

        tokio::task::spawn_blocking(move || {
            let res = vee_spell::install_dictionary(&dict, &install_dir, &repo, &branch, |ev| {
                let _ = tx.send(SpellAsyncEvent::Install(ev));
            });
            if let Err(e) = res {
                vee_spell::log_error(format!("install '{dict}' failed: {e:#}"));
                let _ = tx.send(SpellAsyncEvent::Install(SpellInstallEvent::Failed {
                    dict,
                    error: format!("{e:#}"),
                }));
            }
        });
    }

    pub fn uninstall_spell_dictionary(&mut self, dict: &str) {
        let dict = dict.trim();
        let Some(install_dir) = self.config.spell.effective_install_dir() else {
            return;
        };
        match vee_spell::uninstall_dictionary(dict, &install_dir) {
            Ok(removed) => {
                self.restart_spell_lsp();
                let msg = if removed {
                    format!("{dict} uninstalled")
                } else {
                    format!("{dict} was not installed in {}", install_dir.display())
                };
                self.status_message = format!("Spell: {msg}");
                self.upsert_notification(
                    Some(format!("spell:{dict}")),
                    "Spell",
                    msg,
                    NotificationLevel::Info,
                    Some(std::time::Duration::from_secs(3)),
                );
            }
            Err(e) => {
                vee_spell::log_error(format!("uninstall '{dict}' failed: {e:#}"));
                self.upsert_notification(
                    Some(format!("spell:{dict}")),
                    "Spell",
                    format!("Uninstall {dict} failed: {e}"),
                    NotificationLevel::Error,
                    Some(std::time::Duration::from_secs(5)),
                );
            }
        }
    }

    pub(crate) fn restart_spell_lsp(&mut self) {
        let sid = "vee-spell";
        self.local_spell_engine = None;
        self.invalidate_lsp_buffer_cache();
        self.lsp_clients.retain(|k, _| k.server_id != sid);
        self.lsp_spawning.retain(|k| k.server_id != sid);
        self.lsp_spawn_errors.retain(|k, _| k.server_id != sid);
        self.lsp_server_display_names.remove(sid);
        self.lsp_opened_docs.retain(|(k, _)| k.server_id != sid);
        self.lsp_diagnostics.retain(|(_, k), _| k.server_id != sid);

        let all_buf_ids: Vec<BufferId> = self.buffers.keys().copied().collect();
        for bid in &all_buf_ids {
            self.rebuild_buffer_diagnostics(*bid);
        }
        for bid in all_buf_ids {
            self.ensure_lsp_for_buffer(bid);
        }
    }

    pub(crate) fn poll_spell_events(&mut self) -> bool {
        let mut changed = false;
        while let Ok(ev) = self.spell_event_rx.try_recv() {
            changed = true;
            match ev {
                SpellAsyncEvent::CatalogLoaded {
                    specs,
                    open_picker_if_active,
                } => {
                    let count = specs.len();
                    self.spell_catalog_loading = false;
                    self.spell_catalog = Some(specs.clone());
                    if open_picker_if_active
                        && self
                            .finder
                            .as_ref()
                            .is_some_and(|f| f.kind == PickerKind::Spell)
                    {
                        let items = self.build_spell_picker_items(&specs);
                        if let Some(sess) = &mut self.finder {
                            sess.all_items = items;
                        }
                        self.update_finder_results();
                    }
                    self.upsert_notification(
                        Some("spell:catalog".into()),
                        "Spell",
                        format!("Loaded {count} dictionaries"),
                        NotificationLevel::Success,
                        Some(std::time::Duration::from_millis(2500)),
                    );
                }
                SpellAsyncEvent::CatalogFailed(err) => {
                    self.spell_catalog_loading = false;
                    // Fall back to curated built-in catalog so the picker still works offline.
                    let fallback = vee_spell::manager::builtin_fallback_catalog();
                    self.spell_catalog = Some(fallback.clone());
                    if self
                        .finder
                        .as_ref()
                        .is_some_and(|f| f.kind == PickerKind::Spell)
                    {
                        let items = self.build_spell_picker_items(&fallback);
                        if let Some(sess) = &mut self.finder {
                            sess.all_items = items;
                        }
                        self.update_finder_results();
                    }
                    self.upsert_notification(
                        Some("spell:catalog".into()),
                        "Spell",
                        format!("Catalog fetch failed (using offline list): {err}"),
                        NotificationLevel::Info,
                        Some(std::time::Duration::from_secs(5)),
                    );
                }
                SpellAsyncEvent::Install(SpellInstallEvent::Progress { dict, stage }) => {
                    self.upsert_notification(
                        Some(format!("spell:{dict}")),
                        "Spell",
                        format!("{dict}: {stage}"),
                        NotificationLevel::Progress,
                        None,
                    );
                }
                SpellAsyncEvent::Install(SpellInstallEvent::Completed {
                    dict,
                    dict_dir: _,
                    files_downloaded,
                }) => {
                    self.spell_installing.remove(&dict);
                    self.restart_spell_lsp();
                    let msg = format!("{dict} installed ({files_downloaded} file(s))");
                    self.status_message = format!("Spell: {msg}");
                    self.upsert_notification(
                        Some(format!("spell:{dict}")),
                        "Spell",
                        msg,
                        NotificationLevel::Success,
                        Some(std::time::Duration::from_secs(4)),
                    );
                }
                SpellAsyncEvent::Install(SpellInstallEvent::Failed { dict, error }) => {
                    self.spell_installing.remove(&dict);
                    self.status_message = format!("Spell: {dict} failed: {error}");
                    self.upsert_notification(
                        Some(format!("spell:{dict}")),
                        "Spell",
                        format!("{dict} failed: {error}"),
                        NotificationLevel::Error,
                        Some(std::time::Duration::from_secs(6)),
                    );
                }
            }
        }
        changed
    }

    // ========================================================================
    // Grapple (`grapple.nvim`) per-branch quick list
    // ========================================================================
}
