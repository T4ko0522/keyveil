# Phase 1　プロジェクト基盤

[nh の再検証](https://github.com/T4ko0522/keyveil/actions/runs/51947315119/job/160611293462)はフォント取得を通過し、フック 2 件の同梱漏れで失敗した。[#98](https://github.com/T4ko0522/keyveil/issues/98#issuecomment-8093519267) の修正で Pi と OpenCode のフックをビルド入力に加え、ローカルで `.#keyveil-plugin-nh` のビルドが成功した。

[CI の Clippy](https://github.com/T4ko0522/keyveil/actions/runs/51947315119/job/160611389376) が検出したフック設定の `unwrap()` を除去した。ファイル名のないパスを拒否する試験を含む 15 件と、本実装全体で同じ Clippy 検査が成功した。

[フォントの取得失敗 #73](https://github.com/T4ko0522/keyveil/issues/73#issuecomment-8093096915) を受け、IBM Plex Sans JP とライセンスに同じリビジョンの配布元を追加した。先頭 URL を無効にした Nix ビルドで、両方とも既存のハッシュで検証できた。Flake の評価と全 10 件の割り当て試験も成功した。

[ランナーの通信断 #73](https://github.com/T4ko0522/keyveil/issues/73) を受け、Flake の評価とビルドを分離。独立した Rust ビルド 6 件を別々のランナーに割り当てた。ローカルで全 10 件の割り当て、モジュール 2 件と AppImage ツールのビルド、配布試験 2 件が成功。

[分割後の CI](https://github.com/T4ko0522/keyveil/actions/runs/51940255476) で Flake の評価と 7 組への分割を確認した。nh プラグインは[フォント取得時の HTTP 503](https://github.com/T4ko0522/keyveil/issues/73#issuecomment-8091790284)で失敗。以前の通信断の原因は未確定で、全組と配布試験の完走は未確認。別途 [Clippy が指摘した systemd の試験](https://github.com/T4ko0522/keyveil/actions/runs/51940255476/job/160589254831)は、作業ツリーの `std::slice::from_ref` を使う版で対象の Clippy と回帰試験 1 件が成功した。

共通設定・診断、Unix ソケットの契約を実装。Rune を仕様の revision に固定し、CI を定義した。

本実装と PoC の Rune を `6e57ad7` に更新。Nix のソース取得と CLI ビルドを確認し、描画・認証の 149 件（2 件は対象外）と認証 PoC の 7 件が成功した。

[従来の CI](https://github.com/T4ko0522/keyveil/actions/runs/50480145733) は待ち時間込みで 13 分 26 秒。[並列化後の再計測](https://github.com/T4ko0522/keyveil/actions/runs/50535614520) は全 8 ジョブが成功し、9 分 52 秒。後続 6 ジョブで Nix ストアのキャッシュを復元した。最長はプレビューの 9 分 45 秒。

[ルートの README](../../README.md) にロゴと概要を掲載。ヘッダーはロゴの右に IBM Plex Sans Light で「Keyveil」を配置し、SVG の描画を確認した。

- [作業項目と完了条件](foundation.md)
- [関連する製品仕様](../../spec.md)

[CI の隔離 D-Bus 起動失敗 #42](https://github.com/T4ko0522/keyveil/issues/42) に対応。Polkit と公開状態の試験は専用のバス設定を指定し、ホストのセッション設定への依存を外した。対象 2 件はローカルで成功した。
