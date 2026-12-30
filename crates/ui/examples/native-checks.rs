fn main() {
    let mut args = std::env::args_os().skip(1);
    let name = match (args.next(), args.next()) {
        (Some(name), None) => name.into_string().ok(),
        _ => None,
    };
    pell_ui::native_check(name.as_deref().unwrap_or_default());
}
