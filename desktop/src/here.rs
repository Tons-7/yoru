#[cfg(windows)]
macro_rules! here {
    () => {
        "this PC"
    };
    (This) => {
        "This PC"
    };
}

#[cfg(target_os = "macos")]
macro_rules! here {
    () => {
        "this Mac"
    };
    (This) => {
        "This Mac"
    };
}

#[cfg(not(any(windows, target_os = "macos")))]
macro_rules! here {
    () => {
        "this computer"
    };
    (This) => {
        "This computer"
    };
}
