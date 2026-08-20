bin := "target/debug/sdb"

@default:
    cargo test --lib
    cargo run "aplpe"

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
