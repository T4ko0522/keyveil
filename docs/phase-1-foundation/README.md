# Phase 1　プロジェクト基盤

共通設定・診断、Unix ソケットの契約を実装。Rune を仕様の revision に固定し、CI を定義した。

[従来の CI](https://github.com/T4ko0522/keyveil/actions/runs/50480145733) は待ち時間込みで 13 分 26 秒。[並列化後の初回](https://github.com/T4ko0522/keyveil/actions/runs/50534737546) はプレビューと並行して開発ツールを 35 秒で準備し、後続 6 ジョブで Nix ストアのキャッシュを復元した。本実装の Clippy で停止したため、画素検査を修正して再計測する。

- [作業項目と完了条件](foundation.md)
- [関連する製品仕様](../../keyveil-spec.md)
