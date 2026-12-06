pub mod backends;
pub mod buffer;
pub mod fsm;
pub mod signals;

#[cfg(test)]
mod tests;

pub use backends::{FrameSource, RawRgbFrame, open_frame_source};
pub use buffer::{BufferedJpegFrame, VisionRingBuffer, encode_rgb_region_jpeg_b64};
pub use fsm::{FsmSettings, FusionTriggerFsm, TriggerDecision};
pub use signals::{FrameSignals, analyze_tiny_frame, downsample_to_tiny_rgb};
