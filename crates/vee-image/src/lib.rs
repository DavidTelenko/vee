//! Terminal image decoding, capability detection, layout, and Kitty Graphics Protocol rendering.
//!
//! Designed exclusively for terminals supporting the Kitty Graphics Protocol
//! (e.g. Ghostty, Kitty, WezTerm, Konsole, and tmux passthrough to those terminals).
//! On unsupported terminals all graphics operations are guaranteed no-ops.

pub mod formats;
pub mod kitty;
pub mod layout;
pub mod manager;
pub mod terminal;

pub use formats::{
    ImageInfo, MAX_ENCODED_DIMENSION, MAX_PASSTHROUGH_PNG_BYTES, MIN_SVG_PREVIEW_DIMENSION,
    PreparedImage, SUPPORTED_IMAGE_EXTENSIONS, format_file_size, is_image_path, is_svg_path,
    looks_like_svg, prepare_image, probe_image_info, render_svg_to_png, render_svg_to_png_file,
};
pub use kitty::{
    KITTY_CHUNK_SIZE, MAX_PLACEHOLDER_DIM, write_delete_all, write_delete_image,
    write_delete_placement, write_place_image, write_place_image_with_offset, write_transmit_png,
    write_virtual_placement,
};
pub use layout::{CellRect, MAX_ZOOM, MIN_ZOOM, clamp_zoom, fit_image_rect};
pub use manager::{ImageManager, ImagePlacementRequest, PlaceholderPlacement};
pub use terminal::{
    GraphicsProtocol, KITTY_QUERY_IMAGE_ID, ProbeOutcome, TerminalCapabilities, TerminalCellSize,
    TmuxInfo, detect_from_env, detect_tmux_capabilities, kitty_graphics_query_bytes,
    parse_kitty_graphics_probe, parse_tmux_display_output, query_terminal_cell_size,
    query_terminal_cell_size_with_tmux, query_tmux_info, resolve_capabilities,
    wrap_tmux_passthrough,
};
