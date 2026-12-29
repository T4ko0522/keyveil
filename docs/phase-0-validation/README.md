# Phase 0　技術検証

初期検証は P01〜P14。その後、対応環境とデスクトップ認証（P15 ・ P16）、認可サービスと表示先の照合（P17〜P22）を検証した。採否・模擬した条件・未確認の範囲は [PoC 一覧](../poc/README.md) から確認できる。

- [作業項目と完了条件](validation.md)

[OpenCode のモデル判別](../poc/p08-agent-identity/implementation.md)、[模擬ロックの失効](../poc/p12-session-lock/implementation.md)、[実 logind の負荷と Niri の提示時間](../poc/p13-performance/implementation.md)、[模擬要求の journal](../poc/p14-logging/implementation.md) を確認した。Nix 版のネイティブ起動と[仮想出力の切替](../poc/p03-input-region/implementation.md#仮想-2-出力での切替)も確認した。実機での追加検証は [モニターの再接続](../poc/p02-layer-shell/implementation.md#映像ケーブルの抜き差し)と[ロック・サスペンド](../poc/p12-session-lock/implementation.md#実機での短時間ロックとサスペンド)を参照。
