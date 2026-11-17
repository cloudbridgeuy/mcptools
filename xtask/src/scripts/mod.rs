pub mod deps;
pub mod install;
pub mod install_binary;
pub mod lint;
pub mod release;

// Re-export for backward compatibility
pub use install::install;
