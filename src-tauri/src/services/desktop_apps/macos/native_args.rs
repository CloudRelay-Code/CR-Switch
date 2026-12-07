#[derive(Debug, Eq, PartialEq)]
pub(super) enum Role {
    Main,
    Helper,
    Isolated,
}

pub(super) fn process_role(raw: &[u8]) -> Option<Role> {
    let (count, payload) = raw.split_at_checked(size_of::<i32>())?;
    let argc = usize::try_from(i32::from_ne_bytes(count.try_into().ok()?)).ok()?;
    if argc == 0 {
        return None;
    }
    let end = payload.iter().position(|byte| *byte == 0)?;
    let payload = &payload[end + 1..];
    let start = payload.iter().position(|byte| *byte != 0)?;
    let mut remaining = &payload[start..];
    let mut role = Role::Main;
    for index in 0..argc {
        let end = remaining.iter().position(|byte| *byte == 0)?;
        let argument = &remaining[..end];
        remaining = &remaining[end + 1..];
        if index == 0 {
            continue;
        }
        if argument == b"--type" || argument.starts_with(b"--type=") {
            role = Role::Helper;
        } else if role == Role::Main
            && (argument == b"--user-data-dir" || argument.starts_with(b"--user-data-dir="))
        {
            role = Role::Isolated;
        }
    }
    Some(role)
}

#[cfg(test)]
#[path = "native_tests.rs"]
mod tests;
