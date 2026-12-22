//! Numbers used once, which tell one activation or one context epoch from
//! every other.

use std::fs;
use std::io::Read;
use std::time::{SystemTime, UNIX_EPOCH};

/// A number no earlier call returned, in this process or another.
/// It comes from the operating system's source of random numbers. Should
/// that be unreadable, the clock and this process's ID stand in: the value
/// only has to differ from the ones before it, not be secret.
pub fn nonce() -> u64 {
    let mut bytes = [0u8; 8];
    let random =
        fs::File::open("/dev/urandom").and_then(|mut source| source.read_exact(&mut bytes));
    if random.is_ok() {
        return u64::from_le_bytes(bytes);
    }
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    (now.as_secs() << 30) ^ u64::from(now.subsec_nanos()) ^ (u64::from(std::process::id()) << 44)
}
