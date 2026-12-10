set -o pipefail
cargo fmt --all --check 2>&1 | tail -5; echo "fmt=$?"
cargo clippy -q -p cadmpeg-codec-alibre --all-targets -- -D warnings 2>&1 | tail -15; echo "clippy=$?"
cargo test -q -p cadmpeg-codec-alibre 2>&1 | grep -E "^test result|FAILED|panicked|failures:" | head -30
