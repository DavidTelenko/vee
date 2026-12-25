use std::collections::HashSet;
use std::fs::File;
use std::io::{BufReader, Read};
use std::path::Path;

use anyhow::{Context, Result, anyhow};
use flate2::read::GzDecoder;

const ROOT_ID: u32 = 0;
const EOW_ID: u32 = 1;

/// Result of looking up a word in a dictionary [`Trie`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LookupResult {
    Valid,
    Forbidden,
    Unknown,
}

#[derive(Debug, Clone, Default)]
struct TrieNode {
    is_eow: bool,
    children: Vec<(char, u32)>,
}

impl TrieNode {
    #[inline]
    fn get_child(&self, ch: char) -> Option<u32> {
        self.children
            .iter()
            .find(|&&(c, _)| c == ch)
            .map(|&(_, id)| id)
    }

    #[inline]
    fn set_child(&mut self, ch: char, id: u32) {
        if let Some(slot) = self.children.iter_mut().find(|(c, _)| *c == ch) {
            slot.1 = id;
        } else {
            self.children.push((ch, id));
        }
    }
}

/// Compact Trie/DAWG supporting CSpell `TrieXv3`/`TrieXv4` (`.trie`, `.trie.gz`)
/// and plain word lists (`.txt`, `.txt.gz`).
#[derive(Debug, Clone)]
pub struct Trie {
    nodes: Vec<TrieNode>,
}

impl Default for Trie {
    fn default() -> Self {
        Self::new()
    }
}

impl Trie {
    pub fn new() -> Self {
        let root = TrieNode::default();
        let eow = TrieNode {
            is_eow: true,
            children: Vec::new(),
        };
        Self {
            nodes: vec![root, eow],
        }
    }

    pub fn is_empty(&self) -> bool {
        self.nodes[ROOT_ID as usize].children.is_empty()
    }

    /// Loads a `.trie`, `.trie.gz`, `.txt`, or `.txt.gz` dictionary from disk.
    pub fn load_from_path(path: &Path) -> Result<Self> {
        let name = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        let is_gz = name.ends_with(".gz");
        let is_trie = name.ends_with(".trie") || name.ends_with(".trie.gz");

        let file = File::open(path)
            .with_context(|| format!("failed to open dictionary file {}", path.display()))?;
        let mut content = String::new();
        if is_gz {
            let mut decoder = GzDecoder::new(BufReader::new(file));
            decoder
                .read_to_string(&mut content)
                .with_context(|| format!("failed to gunzip dictionary {}", path.display()))?;
        } else {
            let mut reader = BufReader::new(file);
            reader
                .read_to_string(&mut content)
                .with_context(|| format!("failed to read dictionary {}", path.display()))?;
        }

        if is_trie {
            Self::from_trie_v3(&content)
                .with_context(|| format!("failed to parse TrieXv3 {}", path.display()))
        } else {
            Ok(Self::from_word_list(&content))
        }
    }

    /// Parses a plain text CSpell word list (one entry per line).
    pub fn from_word_list(src: &str) -> Self {
        let mut trie = Self::new();
        for raw_line in src.lines() {
            trie.insert_word_list_entry(raw_line);
        }
        trie
    }

    /// Inserts a single plain-text word (or CSpell word-list entry supporting `!forbidden`,
    /// `~case-insensitive`, and `+`/`*` compound markers) into the trie.
    pub fn insert_word_list_entry(&mut self, raw_line: &str) {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            return;
        }
        // Strip inline comments (`word # comment`).
        let entry = line.split('#').next().unwrap_or("").trim();
        if entry.is_empty() {
            return;
        }
        if let Some(forbidden) = entry.strip_prefix('!') {
            let w = forbidden.trim();
            if !w.is_empty() {
                self.insert_raw(&format!("!{w}"));
                self.insert_raw(&format!("!{}", w.to_lowercase()));
            }
            return;
        }
        let cleaned = entry
            .trim_start_matches('+')
            .trim_start_matches('*')
            .trim_end_matches('+')
            .trim_end_matches('*');
        if cleaned.is_empty() {
            return;
        }
        if let Some(ci) = cleaned.strip_prefix('~') {
            if !ci.is_empty() {
                self.insert_raw(&format!("~{}", ci.to_lowercase()));
            }
        } else {
            self.insert_raw(cleaned);
            let lower = cleaned.to_lowercase();
            if lower != cleaned {
                self.insert_raw(&format!("~{lower}"));
            }
        }
    }

    /// Inserts a single word directly into the trie (creating fresh mutable nodes along the path).
    pub fn insert_raw(&mut self, word: &str) {
        let mut curr = ROOT_ID;
        let mut parent = ROOT_ID;
        let mut via_ch = '\0';
        for ch in word.chars() {
            if curr == EOW_ID {
                let cloned = self.nodes.len() as u32;
                self.nodes.push(TrieNode {
                    is_eow: true,
                    children: Vec::new(),
                });
                self.nodes[parent as usize].set_child(via_ch, cloned);
                curr = cloned;
            }
            let next = if let Some(existing) = self.nodes[curr as usize].get_child(ch) {
                existing
            } else {
                let id = self.nodes.len() as u32;
                self.nodes.push(TrieNode::default());
                self.nodes[curr as usize].set_child(ch, id);
                id
            };
            parent = curr;
            via_ch = ch;
            curr = next;
        }
        if curr != EOW_ID {
            self.nodes[curr as usize].is_eow = true;
        }
    }

    /// Parses CSpell's `TrieXv3` / `TrieXv4` serialized trie format.
    pub fn from_trie_v3(src: &str) -> Result<Self> {
        let mut lines = src.lines();
        let mut header_rows: Vec<&str> = Vec::new();
        let mut found_data = false;

        for line in &mut lines {
            let trimmed = line.trim();
            if trimmed.contains("__DATA__") {
                found_data = true;
                break;
            }
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            header_rows.push(trimmed);
        }

        if !found_data {
            return Err(anyhow!("missing __DATA__ marker in trie file"));
        }
        if header_rows.len() < 2
            || (!header_rows[0].starts_with("TrieXv3") && !header_rows[0].starts_with("TrieXv4"))
        {
            return Err(anyhow!(
                "unsupported trie header: {:?}",
                header_rows.first()
            ));
        }
        let radix: u32 = header_rows[1]
            .strip_prefix("base=")
            .and_then(|s| s.parse().ok())
            .ok_or_else(|| anyhow!("invalid radix header: {}", header_rows[1]))?;
        if !(2..=36).contains(&radix) {
            return Err(anyhow!("radix out of range: {radix}"));
        }

        let mut trie = Self::new();
        // Maps TrieXv3 node index -> `trie.nodes` index.
        let mut node_table: Vec<u32> = vec![ROOT_ID, EOW_ID];
        // Stack of (parent_node_id, edge_char). Index 0 is dummy; valid entries at 1..=depth.
        let mut stack: Vec<(u32, char)> = vec![(ROOT_ID, '\0')];
        let mut curr: u32 = ROOT_ID;
        let mut depth: usize = 0;

        #[derive(Clone, Copy, PartialEq, Eq)]
        enum ParseMode {
            Main,
            Back,
            Reference,
            Escape,
            EscapeDouble,
        }

        let mut mode = ParseMode::Main;
        let mut ref_buf = String::new();

        let insert_char = |ch: char,
                           trie: &mut Trie,
                           node_table: &mut Vec<u32>,
                           stack: &mut Vec<(u32, char)>,
                           curr: &mut u32,
                           depth: &mut usize| {
            if *curr == EOW_ID {
                let (parent_id, edge_ch) = stack[*depth];
                let cloned = trie.nodes.len() as u32;
                trie.nodes.push(TrieNode {
                    is_eow: true,
                    children: Vec::new(),
                });
                trie.nodes[parent_id as usize].set_child(edge_ch, cloned);
                node_table.push(cloned);
                *curr = cloned;
            }
            let parent_id = *curr;
            let next_id = if let Some(existing) = trie.nodes[parent_id as usize].get_child(ch) {
                existing
            } else {
                let id = trie.nodes.len() as u32;
                trie.nodes.push(TrieNode::default());
                trie.nodes[parent_id as usize].set_child(ch, id);
                id
            };
            node_table.push(next_id);
            *depth += 1;
            if *depth < stack.len() {
                stack[*depth] = (parent_id, ch);
            } else {
                stack.push((parent_id, ch));
            }
            *curr = next_id;
        };

        let back_step = |num: usize, stack: &[(u32, char)], curr: &mut u32, depth: &mut usize| {
            if num == 0 || *depth == 0 {
                return;
            }
            let step = num.min(*depth);
            *depth -= step;
            *curr = stack[*depth + 1].0;
        };

        for line in lines {
            for ch in line.chars() {
                if ch == '\r' || ch == '\n' {
                    continue;
                }
                loop {
                    match mode {
                        ParseMode::Main => {
                            match ch {
                                '$' => {
                                    if trie.nodes[curr as usize].children.is_empty() && depth > 0 {
                                        let (parent_id, edge_ch) = stack[depth];
                                        trie.nodes[parent_id as usize].set_child(edge_ch, EOW_ID);
                                        if node_table.last() == Some(&curr) {
                                            node_table.pop();
                                        }
                                        curr = EOW_ID;
                                    } else {
                                        trie.nodes[curr as usize].is_eow = true;
                                    }
                                    back_step(1, &stack, &mut curr, &mut depth);
                                    mode = ParseMode::Back;
                                }
                                '<' => {
                                    back_step(1, &stack, &mut curr, &mut depth);
                                    mode = ParseMode::Back;
                                }
                                '#' => {
                                    ref_buf.clear();
                                    mode = ParseMode::Reference;
                                }
                                '\\' => {
                                    mode = ParseMode::Escape;
                                }
                                _ => {
                                    insert_char(
                                        ch,
                                        &mut trie,
                                        &mut node_table,
                                        &mut stack,
                                        &mut curr,
                                        &mut depth,
                                    );
                                }
                            }
                            break;
                        }
                        ParseMode::Back => {
                            if ch == '<' {
                                back_step(1, &stack, &mut curr, &mut depth);
                                break;
                            } else if ('2'..='9').contains(&ch) {
                                let n = (ch as u8 - b'0') as usize - 1;
                                back_step(n, &stack, &mut curr, &mut depth);
                                break;
                            } else {
                                mode = ParseMode::Main;
                                // Re-process `ch` in Main mode.
                            }
                        }
                        ParseMode::Reference => {
                            if ch == ';' {
                                if let Ok(r) = usize::from_str_radix(&ref_buf, radix)
                                    && let Some(&target) = node_table.get(r + 1)
                                    && depth > 0
                                {
                                    let (parent_id, edge_ch) = stack[depth];
                                    trie.nodes[parent_id as usize].set_child(edge_ch, target);
                                    node_table.pop();
                                    curr = target;
                                }
                                ref_buf.clear();
                                mode = ParseMode::Main;
                            } else {
                                ref_buf.push(ch);
                            }
                            break;
                        }
                        ParseMode::Escape => {
                            if ch == '\\' {
                                mode = ParseMode::EscapeDouble;
                            } else {
                                insert_char(
                                    ch,
                                    &mut trie,
                                    &mut node_table,
                                    &mut stack,
                                    &mut curr,
                                    &mut depth,
                                );
                                mode = ParseMode::Main;
                            }
                            break;
                        }
                        ParseMode::EscapeDouble => {
                            let resolved = match ch {
                                'n' => '\n',
                                'r' => '\r',
                                '\\' => '\\',
                                other => other,
                            };
                            insert_char(
                                resolved,
                                &mut trie,
                                &mut node_table,
                                &mut stack,
                                &mut curr,
                                &mut depth,
                            );
                            mode = ParseMode::Main;
                            break;
                        }
                    }
                }
            }
        }

        Ok(trie)
    }

    #[inline]
    fn find_exact_from(&self, start_id: u32, word: &str) -> bool {
        let mut curr = start_id;
        for ch in word.chars() {
            match self.nodes[curr as usize].get_child(ch) {
                Some(next) => curr = next,
                None => return false,
            }
        }
        self.nodes[curr as usize].is_eow
    }

    /// Checks whether `word` is valid, forbidden, or unknown in this dictionary.
    pub fn lookup(&self, word: &str) -> LookupResult {
        let lower = word.to_lowercase();

        // 1. Check forbidden words (`!` prefix).
        if let Some(forbid_root) = self.nodes[ROOT_ID as usize].get_child('!')
            && (self.find_exact_from(forbid_root, word)
                || self.find_exact_from(forbid_root, &lower))
        {
            return LookupResult::Forbidden;
        }

        // 2. Exact match at root.
        if self.find_exact_from(ROOT_ID, word) {
            return LookupResult::Valid;
        }

        // 3. Lowercase match at root.
        if lower != word && self.find_exact_from(ROOT_ID, &lower) {
            return LookupResult::Valid;
        }

        // 4. Case-insensitive / accent-stripped `~` subtree.
        if let Some(ci_root) = self.nodes[ROOT_ID as usize].get_child('~')
            && self.find_exact_from(ci_root, &lower)
        {
            return LookupResult::Valid;
        }

        LookupResult::Unknown
    }

    /// Returns up to `limit` dictionary words starting with `prefix` (case-insensitive),
    /// ordered by shortest length first (BFS) then alphabetically.
    pub fn complete_prefix(&self, prefix: &str, limit: usize) -> Vec<String> {
        if prefix.is_empty() || limit == 0 {
            return Vec::new();
        }
        let lower = prefix.to_lowercase();
        let mut start_nodes: Vec<(u32, String)> = Vec::new();

        if let Some(id) = self.walk_prefix(ROOT_ID, prefix) {
            start_nodes.push((id, prefix.to_string()));
        }
        if lower != prefix
            && let Some(id) = self.walk_prefix(ROOT_ID, &lower)
        {
            start_nodes.push((id, lower.clone()));
        }
        if let Some(ci_root) = self.nodes[ROOT_ID as usize].get_child('~')
            && let Some(id) = self.walk_prefix(ci_root, &lower)
        {
            start_nodes.push((id, lower.clone()));
        }

        if start_nodes.is_empty() {
            return Vec::new();
        }

        let mut results: Vec<String> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();
        let mut queue: std::collections::VecDeque<(u32, String)> =
            start_nodes.into_iter().collect();
        let mut visited: usize = 0;
        const MAX_VISITED: usize = 10_000;

        while let Some((node_id, word)) = queue.pop_front() {
            visited += 1;
            if visited > MAX_VISITED {
                break;
            }
            let node = &self.nodes[node_id as usize];
            if node.is_eow && seen.insert(word.to_lowercase()) {
                results.push(word.clone());
                if results.len() >= limit {
                    break;
                }
            }
            let mut children: Vec<(char, u32)> = node
                .children
                .iter()
                .copied()
                .filter(|&(ch, _)| !matches!(ch, '!' | '+' | ':' | '~'))
                .collect();
            children.sort_by_key(|&(ch, _)| ch);
            for (ch, next_id) in children {
                let mut next_word = String::with_capacity(word.len() + ch.len_utf8());
                next_word.push_str(&word);
                next_word.push(ch);
                queue.push_back((next_id, next_word));
            }
        }

        results
    }

    #[inline]
    fn walk_prefix(&self, start_id: u32, prefix: &str) -> Option<u32> {
        let mut curr = start_id;
        for ch in prefix.chars() {
            curr = self.nodes[curr as usize].get_child(ch)?;
        }
        Some(curr)
    }

    /// Generates spelling suggestions within `max_dist` edit distance using
    /// branch-and-bound Damerau-Levenshtein DFS over the trie.
    pub fn suggest(&self, word: &str, max_dist: usize, limit: usize) -> Vec<(usize, String)> {
        if word.is_empty() || limit == 0 {
            return Vec::new();
        }
        let target: Vec<char> = word.to_lowercase().chars().collect();
        let m = target.len();
        let initial_row: Vec<usize> = (0..=m).collect();

        let mut results: Vec<(usize, String)> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();
        let mut current = String::new();
        let mut visited: usize = 0;
        const MAX_VISITED: usize = 40_000;

        // Search both normal root (skipping special control prefixes) and `~` case-insensitive subtree.
        for &(ch, child_id) in &self.nodes[ROOT_ID as usize].children {
            if matches!(ch, '!' | '+' | ':' | '~') {
                continue;
            }
            if visited >= MAX_VISITED {
                break;
            }
            current.clear();
            current.push(ch);
            self.suggest_dfs(
                child_id,
                ch.to_lowercase().next().unwrap_or(ch),
                &target,
                &initial_row,
                None,
                None,
                max_dist,
                &mut current,
                &mut results,
                &mut seen,
                &mut visited,
                MAX_VISITED,
            );
        }

        results.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        results.truncate(limit);
        results
    }

    #[allow(clippy::too_many_arguments)]
    fn suggest_dfs(
        &self,
        node_id: u32,
        edge_ch_lower: char,
        target: &[char],
        prev_row: &[usize],
        prev_prev_row: Option<&[usize]>,
        prev_ch_lower: Option<char>,
        max_dist: usize,
        current: &mut String,
        results: &mut Vec<(usize, String)>,
        seen: &mut HashSet<String>,
        visited: &mut usize,
        max_visited: usize,
    ) {
        *visited += 1;
        if *visited >= max_visited {
            return;
        }

        let m = target.len();
        let mut curr_row = vec![0usize; m + 1];
        curr_row[0] = prev_row[0] + 1;
        let mut row_min = curr_row[0];

        for j in 1..=m {
            let cost = usize::from(edge_ch_lower != target[j - 1]);
            let mut val = (curr_row[j - 1] + 1)
                .min(prev_row[j] + 1)
                .min(prev_row[j - 1] + cost);

            // Damerau transposition
            if j > 1
                && let (Some(pp_row), Some(pch)) = (prev_prev_row, prev_ch_lower)
                && edge_ch_lower == target[j - 2]
                && pch == target[j - 1]
            {
                val = val.min(pp_row[j - 2] + 1);
            }

            curr_row[j] = val;
            if val < row_min {
                row_min = val;
            }
        }

        let node = &self.nodes[node_id as usize];
        if node.is_eow && curr_row[m] <= max_dist && curr_row[m] > 0 {
            let candidate = current.clone();
            if seen.insert(candidate.to_lowercase()) {
                results.push((curr_row[m], candidate));
            }
        }

        if row_min <= max_dist && current.len() <= m + max_dist {
            for &(next_ch, next_id) in &node.children {
                if matches!(next_ch, '!' | '+' | ':' | '~') {
                    continue;
                }
                if *visited >= max_visited {
                    break;
                }
                let next_lower = next_ch.to_lowercase().next().unwrap_or(next_ch);
                current.push(next_ch);
                self.suggest_dfs(
                    next_id,
                    next_lower,
                    target,
                    &curr_row,
                    Some(prev_row),
                    Some(edge_ch_lower),
                    max_dist,
                    current,
                    results,
                    seen,
                    visited,
                    max_visited,
                );
                current.pop();
            }
        }
    }
}
