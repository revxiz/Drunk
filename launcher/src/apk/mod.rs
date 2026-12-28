//! Reading and verifying Android packages.

pub mod der;
pub mod manifest;
pub mod signing;

/// SHA-256 of Roblox Corporation's APK signing certificate (CN=Roblox Corporation, OU=GameEngine).
/// Roblox rotated its key: v3.1 blocks carry this one, older v3/v2 blocks the original key.
pub const ROBLOX_CERT_SHA256: &str = "2bebd189e8d3106401347056c93d045b61e20e22d0c3cbed85474aeb00a3d12a";
