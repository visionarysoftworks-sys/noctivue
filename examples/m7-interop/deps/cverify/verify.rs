#[no_mangle]
pub extern "C" fn verify(value: i32) {
    if value != 42 {
        std::process::abort();
    }
}
