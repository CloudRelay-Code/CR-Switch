use super::*;

fn procargs(argc: i32, bytes: &[u8]) -> Vec<u8> {
    let mut raw = argc.to_ne_bytes().to_vec();
    raw.extend_from_slice(bytes);
    raw
}

#[test]
fn only_arguments_of_the_selected_launch_are_considered() {
    let main = procargs(2, b"/Applications/ChatGPT.app\0\0ChatGPT\0/path with --type=renderer\0--user-data-dir=/somewhere\0");
    assert_eq!(process_role(&main), Some(Role::Main));
    let helper = procargs(2, b"ChatGPT\0\0ChatGPT\0--type=renderer\0");
    assert_eq!(process_role(&helper), Some(Role::Helper));
    let isolated = procargs(3, b"ChatGPT\0\0ChatGPT\0--user-data-dir\0/somewhere\0");
    assert_eq!(process_role(&isolated), Some(Role::Isolated));
    assert_eq!(process_role(&procargs(3, b"ChatGPT\0\0ChatGPT\0")), None);
    assert_eq!(process_role(&procargs(0, b"ChatGPT\0")), None);
}
