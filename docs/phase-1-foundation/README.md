# Phase 1　プロジェクト基盤

共通設定・診断、Unix ソケットの契約を実装。Rune を仕様の revision に固定し、CI を定義した。

[従来の CI](https://github.com/T4ko0522/keyveil/actions/runs/50480145733) は全体 13 分 18 秒のうちプレビューのビルドが 7 分 23 秒。プレビューと並行して開発ツールを準備し、後続の 6 ジョブで Nix ストアのキャッシュを共有する。次回の Actions でキャッシュの復元と所要時間を確認する。

- [作業項目と完了条件](foundation.md)
- [関連する製品仕様](../../keyveil-spec.md)
