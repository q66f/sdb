bin := "target/debug/sdb"

@default:
    cargo test

@b:
    cargo build

@r *a:
    cargo run {{a}}

@t *a:
    cargo run -- {{a}}

@s *a:
    cargo build && strace {{bin}} {{a}}

@install:
    cargo install --path . --root /usr/local/
