# P08　実行元識別の検証

2026-12-19、`nix develop -c cargo test -p keyveil-agent --lib --test contract` で契約 12 件と単体 2 件が成功。申告との競合、未知の実行元、環境ヒントの競合、長いモデル名、オプションの解析境界を確認した。

`identify_current` が祖先の実行ファイルを調べ、最も近い既知ハーネスが Codex の場合だけ cmdline を 64 KiB まで解析する。読み取り後に実行ファイルを再確認する。モデルとローカルプロバイダーは既知の公開名に限る。位置引数、未知のオプション、`--` 以後は採用しない。生の引数は消去し、環境の手掛かりは存在だけを使う。

全ハーネスの実セッションと Nix ラッパー経由は未確認。

## OpenCode のプラグイン

2026-12-20、`nix develop -c cargo run --offline --manifest-path poc/Cargo.toml -p keyveil-agent-poc --bin opencode_plugin -- "$(command -v opencode)"` を実行した。OpenCode 2.6.4 の shell ツールを一時 HOME とループバックだけのネットワーク名前空間で動かし、Rust の模擬 API を使った。

起動引数からの推定を除いて比較。無効時は設定の claude-opus-4-6、有効時はセッションが一致し呼び出し ID が付き、選択中の claude-sonnet-4-6 を取得した。同じ環境からプラグインの項目だけ除くと設定値に戻った。並行呼び出しの検証は後述。

## Nix ラッパー経由の Claude Code

2026-12-20、Claude Code 2.1.353 を一時 HOME と外部経路のないネットワーク名前空間で起動。Rust のローカル模擬 API で Bash ツールから `identify_current` を呼び、祖先に Nix ストアの `.claude-wrapped` が存在することを確認した。プロンプトの前に `--model claude-sonnet-4-6` を指定した場合、Claude を検出し、モデルは推定、接続先は不明だった。外部 API と認証は使用していない。

## OpenCode の並行呼び出し

同じ手順の模擬 API が一つの応答に異なる ID の shell 呼び出しを 2 件含める。Rust のプローブは互いの到達を最大 10 秒待ち、双方が合流点を通過した記録を要求する。同じ CLI 内で実行が重なったことを確認した。

一方はセッションと呼び出し ID が一致し、選択中の claude-sonnet-4-6 を取得した。もう一方はプラグイン情報を持たず、設定の claude-opus-4-6 に推定が戻った。プラグインが一意に決められない並行実行で情報を渡さない挙動と整合する。情報を持つ場合は、模擬 API の呼び出し ID とも一致した。

同じセッションの 2 件を検証した。複数セッション・異なるモデルが混在する呼び出しと全スケジュールは未検証。

## 作業場所と実行元の再検証

`opencode_plugin` の Rust テストで空白・引用符を含むパスの引数と並行要求の出力先を確認した。CLI の `broker_cross_process_scope_and_lifetime` で、ストア外のラッパー風の実行名には前回の比較情報を返さないことを確認した。[Issue #38](https://github.com/T4ko0522/keyveil/issues/38)

## OpenCode と DeepSeek の識別

上記の `opencode_plugin` を OpenCode 2.6.6 で再実行した。`run --standalone --auto` から OpenAI 互換の模擬 API に `deepseek-v4-flash` を要求し、shell の子プロセスでセッションと選択モデルの一致を確認した。プラグインが伝えるプロバイダー名は deepseek だが、接続先はループバックのため Keyveil の送信先は不明となる。

[単独起動時の識別漏れ #43](https://github.com/T4ko0522/keyveil/issues/43) は引数解析を修正し、DeepSeek 直接・ OpenCode 経由・ OpenRouter 経由を単体試験で区別した。OpenCode の無料枠への実要求は HTTP 429 で、実モデルの応答は未確認。

Codex セッション内で `nix develop -c cargo test --manifest-path poc/Cargo.toml -p keyveil-agent-poc --test codex_session -- --ignored` を実行し、祖先から Codex を検出し、申告なしに OpenAI を推定した。

## Codex の呼び出し時のモデル

[閉域試験の手順](../../phase-10-agent-integration/agents.md#codex-と-opencode-の閉域検証)で [codex_hooks](../../../poc/agent/src/bin/codex_hooks.rs) を実行した。Codex 0.180.0 で従来の 6 条件が通り、モデル取得を有効にする前は一時記録がなかった。

有効化後、模擬 API が `gpt-5.4` の要求を受けた時点で Codex の設定を `gpt-5.5` に変更し、同じ応答から AI Sudo を呼び出した。受付と失敗の両方で `gpt-5.4`、`Inferred`、`ToolCall` を確認。昇格対象は実行していない。
