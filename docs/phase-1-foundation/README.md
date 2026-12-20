# Phase 1　プロジェクト基盤

共通設定・診断、Unix ソケットの契約を実装。Rune を仕様の revision に固定し、CI を定義した。

[従来の CI](https://github.com/T4ko0522/keyveil/actions/runs/50480145733) は待ち時間込みで 13 分 26 秒。[並列化後の再計測](https://github.com/T4ko0522/keyveil/actions/runs/50535614520) は全 8 ジョブが成功し、9 分 52 秒。後続 6 ジョブで Nix ストアのキャッシュを復元した。最長はプレビューの 9 分 45 秒。

[ルートの README](../../README.md) にロゴと概要を掲載。ヘッダーはロゴの右に IBM Plex Sans Light で「Keyveil」を配置し、SVG の描画を確認した。

- [作業項目と完了条件](foundation.md)
- [関連する製品仕様](../../keyveil-spec.md)
