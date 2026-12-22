use std::io;

/// Why there is no picture. The texts are for logs; the tab words its own message.
#[derive(Debug, thiserror::Error)]
pub enum MediaError {
    #[error("not a supported media file")]
    Unsupported,
    #[error("the media file is damaged")]
    Broken,
    #[error("the media file is too large")]
    TooLarge,
    #[error("{0} is not installed")]
    ToolMissing(&'static str),
    #[error("reading the media file took too long")]
    TimedOut,
    #[error("cancelled")]
    Cancelled,
    #[error(transparent)]
    Io(#[from] io::Error),
}
