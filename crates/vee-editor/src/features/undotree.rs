use crate::editor::*;

impl Editor {
    /// Opens the interactive `:Undotree` buffer in a vertical split on the left.
    pub fn open_undotree(&mut self) -> BufferId {
        // If an undotree window is already open, focus it.
        if let Some(existing_win) = self.windows.find_window(|w| {
            self.buffers
                .get(&w.buffer)
                .is_some_and(|b| matches!(b.kind, BufferKind::UndoTree { .. }))
        }) {
            let id = self.windows.windows[&existing_win].buffer;
            self.windows.active = existing_win;
            self.sync_active_buffer_from_window();
            return id;
        }
        let target_id = self.active_buffer;
        let current_undo = self.buffers[&target_id].undo_tree.current_id();
        let (text, mapping) = self.buffers[&target_id].undo_tree.render_tree();
        let id = self.create_buffer(BufferKind::UndoTree { target: target_id }, &text);
        if let Some(b) = self.buffers.get_mut(&id) {
            b.readonly = true;
            if let Some(line_idx) = mapping.iter().position(|n| *n == Some(current_undo)) {
                let clamped = line_idx.min(b.rope.len_lines().saturating_sub(1));
                let ch = b.rope.line_to_char(clamped);
                b.cursors = CursorSet::single(Cursor::point(ch));
            }
        }
        self.undotree_maps.insert(id, (target_id, mapping));
        self.windows
            .split_root(SplitDirection::Vertical, SplitPlacement::Before, id, 0.28);
        self.record_buffer_switch(id);
        id
    }

    /// Toggles the `:Undotree` left vertical split (`<leader>u`).
    pub fn toggle_undotree(&mut self) {
        if let Some(existing_win) = self.windows.find_window(|w| {
            self.buffers
                .get(&w.buffer)
                .is_some_and(|b| matches!(b.kind, BufferKind::UndoTree { .. }))
        }) && self.windows.close_window(existing_win)
        {
            self.sync_active_buffer_from_window();
            return;
        }
        self.open_undotree();
    }

    pub(crate) fn undotree_jump_at_cursor(&mut self) {
        let id = self.active_buffer;
        let line = self
            .active()
            .cursor_line_col(self.active().cursors.primary().head)
            .0;
        if let Some((target_id, mapping)) = self.undotree_maps.get(&id).cloned()
            && let Some(Some(node_id)) = mapping.get(line).copied()
        {
            if let Some(target_buf) = self.buffers.get_mut(&target_id) {
                if let Some(cursors) = target_buf.undo_tree.jump_to(&mut target_buf.rope, node_id) {
                    target_buf.cursors = cursors;
                    target_buf.version += 1;
                    target_buf.dirty = !target_buf.undo_tree.is_at_saved();
                }
                let (txt, new_map) = target_buf.undo_tree.render_tree();
                self.undotree_maps.insert(id, (target_id, new_map));
                if let Some(ut_buf) = self.buffers.get_mut(&id) {
                    ut_buf.set_virtual_content(&txt);
                }
                self.status_message = format!("Undotree: jumped buffer to node #{}", node_id.0);
            }
            self.resync_buffer_after_undo(target_id);
        }
    }

    pub(crate) fn undotree_close_active(&mut self) {
        let id = self.active_buffer;
        if !self.window_close()
            && let Some(target_id) = self.undotree_maps.get(&id).map(|(t, _)| *t)
        {
            self.switch_buffer(target_id);
        }
    }
}
