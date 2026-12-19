# P12　ロックの模擬検証

2026-12-19、Nix 開発環境で `cargo test -p keyveil-daemon --lib lock_never_reactivates_request` を実行。管理状態のロック、ロック中の受付拒否、解除後の失効維持を確認した。実画面のロックやログアウトは行っていない。

次は logind とロッカーの通知順序、サスペンド、UI の秘密破棄、切断後の再送防止を実機で確認する。[結論と制約](summary.md)

`nix develop -c cargo run --manifest-path poc/Cargo.toml -p keyveil-daemon-poc --bin session -- /絶対パス/keyveild /絶対パス/keyveil` を開発用バイナリで実行した。一時 HOME と PATH の Rust 製 loginctl を利用。実際の daemon がロック・非アクティブで失効し、解除後は再送せず新しい要求だけを受け付けた。終了後に試験プロセスを回収した。PATH を設定する配布用ラッパーはこの検証に使わない。
