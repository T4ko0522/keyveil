# P08　実行元識別の検証

2026-12-19、`nix develop -c cargo test -p keyveil-agent --lib --test contract` で契約 12 件と単体 2 件が成功。申告との競合、未知の実行元、環境ヒントの競合、長いモデル名、オプションの解析境界を確認した。

`identify_current` が祖先の実行ファイルを調べ、最も近い既知ハーネスが Codex の場合だけ cmdline を 64 KiB まで解析する。読み取り後に実行ファイルを再確認する。モデルとローカルプロバイダーは既知の公開名に限る。位置引数、未知のオプション、`--` 以後は採用しない。生の引数は消去し、環境の手掛かりは存在だけを使う。

全ハーネスの実セッションと Nix ラッパー経由は未確認。

## OpenCode のプラグイン

2026-12-20、`nix develop -c cargo run --offline --manifest-path poc/Cargo.toml -p keyveil-agent-poc --bin opencode_plugin -- "$(command -v opencode)"` を実行した。OpenCode 2.6.4 の shell ツールを一時 HOME とループバックだけのネットワーク名前空間で動かし、Rust の模擬 API を使った。

起動引数からの推定を除いて比較。無効時は設定の claude-opus-4-6、有効時はセッションが一致し呼び出し ID が付き、選択中の claude-sonnet-4-6 を取得した。同じ環境からプラグインの項目だけ除くと設定値に戻った。並行呼び出しは未確認。

## Nix ラッパー経由の Claude Code

2026-12-20、Claude Code 2.1.353 を一時 HOME と外部経路のないネットワーク名前空間で起動。Rust のローカル模擬 API で Bash ツールから `identify_current` を呼び、祖先に Nix ストアの `.claude-wrapped` が存在することを確認した。プロンプトの前に `--model claude-sonnet-4-6` を指定した場合、Claude を検出し、モデルは推定、接続先は不明だった。外部 API と認証は使用していない。
