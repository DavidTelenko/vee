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
    ImageInfo, MAX_ENCODED_DIMENSION, MAX_PASSTHROUGH_PNG_BYTES, PreparedImage,
    SUPPORTED_IMAGE_EXTENSIONS, format_file_size, is_image_path, prepare_image, probe_image_info,
};
pub use kitty::{
    KITTY_CHUNK_SIZE, write_delete_all, write_delete_image, write_delete_placement,
    write_place_image, write_transmit_png,
};
pub use layout::{CellRect, MAX_ZOOM, MIN_ZOOM, clamp_zoom, fit_image_rect};
pub use manager::{ImageManager, ImagePlacementRequest};
pub use terminal::{
    GraphicsProtocol, KITTY_QUERY_IMAGE_ID, ProbeOutcome, TerminalCapabilities, TerminalCellSize,
    detect_from_env, kitty_graphics_query_bytes, parse_kitty_graphics_probe,
    query_terminal_cell_size, resolve_capabilities, wrap_tmux_passthrough,
};
