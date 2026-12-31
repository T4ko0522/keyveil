# P08　エージェント識別

模擬 API と実 CLI で部分検証。祖先の実行ファイル名から Codex、Claude、OpenCode、Gemini を検出し、既知の環境情報は推定に限定した。申告は検出を上書きせず、アイコンの根拠にも使わない。

Codex は[呼び出し時のモデル](implementation.md#codex-の呼び出し時のモデル)を明示的に有効化すると、後から変更された設定と区別できた。並行スレッドの分離は[模擬ハーネスでの CLI 試験](../../../crates/cli/tests/codex_model.rs)で確認した。

Codex の公開オプションに加え、OpenCode ではプラグインが選択中のモデルを伝えることを確認した。ハーネス名だけでは決めない。Nix ラッパー経由の Claude Code も検出した。同じ OpenCode セッションの並行 shell では、呼び出し ID の一致と、曖昧時の設定値への推定を確認した。引用符を含むパスの確認は模擬応答の生成まで。実 OpenCode で DeepSeek を選択し、模擬 API の接続先を不明と判定した。実モデルの応答は未確認。[手順と実測](implementation.md)
