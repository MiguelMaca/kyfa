//! Parseo de atajos tipo "Ctrl+Shift+F10" a (modificadores, codigo de tecla virtual).
//! Valores numericos de la API de Windows para poder probarlo en cualquier SO.

pub const MOD_ALT: u32 = 0x0001;
pub const MOD_CONTROL: u32 = 0x0002;
pub const MOD_SHIFT: u32 = 0x0004;
pub const MOD_WIN: u32 = 0x0008;
pub const MOD_NOREPEAT: u32 = 0x4000;

pub fn parse(s: &str) -> Option<(u32, u32)> {
    let mut mods = MOD_NOREPEAT;
    let mut vk = None;
    for part in s.split('+').map(|p| p.trim().to_uppercase()) {
        match part.as_str() {
            "CTRL" | "CONTROL" => mods |= MOD_CONTROL,
            "SHIFT" => mods |= MOD_SHIFT,
            "ALT" => mods |= MOD_ALT,
            "WIN" | "SUPER" => mods |= MOD_WIN,
            "" => return None,
            key => {
                if vk.is_some() {
                    return None;
                }
                vk = Some(key_code(key)?);
            }
        }
    }
    vk.map(|k| (mods, k))
}

fn key_code(key: &str) -> Option<u32> {
    let b = key.as_bytes();
    if b.len() == 1 && (b[0].is_ascii_uppercase() || b[0].is_ascii_digit()) {
        return Some(b[0] as u32);
    }
    if let Some(n) = key.strip_prefix('F') {
        if let Ok(n) = n.parse::<u32>() {
            if (1..=24).contains(&n) {
                return Some(0x70 + n - 1);
            }
        }
    }
    Some(match key {
        "INSERT" => 0x2D,
        "DELETE" => 0x2E,
        "HOME" => 0x24,
        "END" => 0x23,
        "PAGEUP" => 0x21,
        "PAGEDOWN" => 0x22,
        "PAUSE" => 0x13,
        "SCROLLLOCK" => 0x91,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parsea_atajos() {
        assert_eq!(
            parse("Ctrl+Shift+F10"),
            Some((MOD_NOREPEAT | MOD_CONTROL | MOD_SHIFT, 0x79))
        );
        assert_eq!(parse("alt+k"), Some((MOD_NOREPEAT | MOD_ALT, b'K' as u32)));
        assert_eq!(parse("F13"), Some((MOD_NOREPEAT, 0x7C)));
        assert_eq!(parse("Ctrl+"), None);
        assert_eq!(parse("Ctrl+Shift"), None);
        assert_eq!(parse("Ctrl+F25"), None);
    }
}
