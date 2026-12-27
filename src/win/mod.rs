pub mod api;
pub mod counters;
pub mod gpu;
pub mod last_words;
pub mod names;
pub mod sampler;
pub mod settings;
pub mod temp;
pub mod window;
pub mod worker;

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// Text up to the first NUL.
pub fn narrow(w: &[u16]) -> String {
    let n = w.iter().position(|&c| c == 0).unwrap_or(w.len());
    String::from_utf16_lossy(&w[..n])
}
