fn main() {
    let args: Vec<String> = std::env::args()
        .skip(1)
        .filter(|a| !a.starts_with("-psn"))
        .collect();
    if args.is_empty() {
        return twingit::window::run();
    }
    if let Err(e) = twingit::daily::command(&args) {
        eprintln!("{e}");
        std::process::exit(1);
    }
}
