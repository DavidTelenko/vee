# Plan: Built-in Oil Archive Perusal, Unpack, and Archive Actions

1. Add `crates/vee-oil/src/archive.rs` (exported from `crates/vee-oil/src/lib.rs`):
   - `ArchiveKind` (`Zip`, `Tar`, `TarGz`, `TarBz2`, `TarXz`, `TarZst`, `SevenZ`) with `detect_archive` / `is_archive` / `parse_format`.
   - `list_archive_entries(archive_path)` using `tar -tf`, `unzip -Z1`, or `7z l -ba -slt`.
   - `ArchiveView`: virtual directory view over an archive's entries at `inner_dir`, rendering Oil-format lines (`../`, `/001 dir/`, `/002 file`) so `vee-ui` Oil rendering and Nerd Font icons work out of the box.
   - `read_archive_file(archive_path, inner_path)` to inspect any file inside an archive (`tar -xOf`, `unzip -p`, `7z x -so`).
   - `unpack_archive(archive_path, dest_dir)` to extract an archive into `<dest_dir>/<stem>/`.
   - `create_archive(source_path, format)` to pack a file or directory into `.7z`, `.zip`, or `.tar.gz` (refusing to overwrite an existing archive).
2. Wire into `crates/vee-editor`:
   - Track `archive_views: HashMap<BufferId, vee_oil::ArchiveView>` on `Editor`.
   - In `oil_select_at_cursor` (`<CR>`/`l`): entering an archive opens `ArchiveView`; inside an archive view, `<CR>`/`l` descends into nested archive folders or opens a file inside the archive in a syntax-highlighted scratch buffer; `h`/`-` navigates up inside the archive and back out to the parent Oil directory.
   - Add `KeyAction::OilUnpack` (`oil_unpack`) and `KeyAction::OilArchive` (`oil_archive`), built-in `<leader>7u` / `<leader>7a` in Oil (matching user's `oil.lua`), and Ex commands `:OilUnpack` / `:OilArchive [7z|zip|tar.gz]`.
3. Add unit tests in `crates/vee-oil/src/archive.rs` and E2E test `e2e_oil_archive_browse_unpack_and_pack` in `crates/vee-editor/src/editor.rs`.
4. Run workspace tests and Helix benchmark, mark item done in `TODO.md`, and commit with co-author.
