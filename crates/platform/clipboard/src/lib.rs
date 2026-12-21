//! Only bounded values cross the native boundary. No borrowed pointers.
const MAX: usize = 128 * 1024;

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    TooLarge,
    Unavailable,
    Failed,
}

#[repr(C)]
struct Text {
    len: i32,
    data: [u8; MAX],
}

#[cfg(any(windows, target_os = "macos"))]
#[expect(
    unsafe_code,
    reason = "By-value ABI. Native code validates the handle, lengths and UTF-8 before use."
)]
unsafe extern "C" {
    safe fn pell_text(owner: isize, limit: i32, input: Text) -> Text;
}

fn packet(write: Option<&str>, limit: usize) -> Result<Text, Error> {
    let mut input = Text {
        len: 0,
        data: [0; MAX],
    };
    if limit > MAX {
        return Err(Error::TooLarge);
    }
    if let Some(value) = write {
        if value.len() > limit {
            return Err(Error::TooLarge);
        }
        if value.is_empty() || value.contains(['\0', char::REPLACEMENT_CHARACTER]) {
            return Err(Error::Failed);
        }
        input.data[..value.len()].copy_from_slice(value.as_bytes());
        input.len = value.len() as i32;
    }
    Ok(input)
}

fn decode(output: &Text, limit: usize) -> Result<String, Error> {
    if output.len == -2 {
        return Err(Error::TooLarge);
    }
    if output.len <= 0 {
        return Err(Error::Failed);
    }
    let len = output.len as usize;
    if len > limit || len > MAX {
        return Err(Error::TooLarge);
    }
    let value = std::str::from_utf8(&output.data[..len]).map_err(|_| Error::Failed)?;
    // Length-delimited reads can contain NUL. Keep the whole value so the
    // editor can explain its refusal. Writes still reject NUL in packet().
    if value.contains(char::REPLACEMENT_CHARACTER) {
        return Err(Error::Failed);
    }
    Ok(value.to_owned())
}

pub fn exchange(owner: isize, write: Option<&str>, limit: usize) -> Result<String, Error> {
    let input = packet(write, limit)?;
    let output = native(owner, limit, input)?;
    let value = decode(&output, limit)?;
    if write.is_some_and(|expected| expected != value) {
        return Err(Error::Failed);
    }
    Ok(value)
}

#[cfg(any(windows, target_os = "macos"))]
fn native(owner: isize, limit: usize, input: Text) -> Result<Text, Error> {
    Ok(pell_text(owner, limit as i32, input))
}

#[cfg(target_os = "linux")]
mod x11;

#[cfg(target_os = "linux")]
use x11::native;

#[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
fn native(_: isize, _: usize, _: Text) -> Result<Text, Error> {
    Err(Error::Unavailable)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn embedded_nul_reaches_paste_validation_but_cannot_be_written() {
        let mut data = packet(None, MAX).expect("read");
        data.data[..3].copy_from_slice(b"a\0b");
        data.len = 3;
        assert_eq!(decode(&data, 3).as_deref(), Ok("a\0b"));
        assert_eq!(decode(&data, 2), Err(Error::TooLarge));
        assert!(matches!(packet(Some("a\0b"), MAX), Err(Error::Failed)));
    }

    #[test]
    fn exact_bytes_and_limits_without_native_access() {
        let value = "🌱\r\nø\r\t";
        let mut data = packet(Some(value), value.len()).expect("fits");
        assert_eq!(decode(&data, value.len()).as_deref(), Ok(value));
        assert_eq!(decode(&data, value.len() - 1), Err(Error::TooLarge));
        data.data[0] = 0xff;
        assert_eq!(decode(&data, MAX), Err(Error::Failed));
        data.len = i32::MAX;
        assert_eq!(decode(&data, MAX), Err(Error::TooLarge));
        for value in ["", "a\0b", "�"] {
            assert!(packet(Some(value), MAX).is_err());
        }
        assert!(packet(Some(&"a".repeat(MAX + 1)), MAX).is_err());
    }
}
