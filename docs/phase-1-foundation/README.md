# Phase 1　プロジェクト基盤

[README](../../README.md) の GIF 3 本を Niri 実機で撮り直し、認証後に完了マークが表示され、パネルが閉じることを各録画で確認した。Codex の `whoami` は `root`、OpenCode 経由の DeepSeek の `uname -s` は `Linux` を返し、いずれも認証キャッシュを使わずに成功した。SSH は一時鍵でループバック接続し、固定コマンドが正常終了。OpenCode と SSH では認可サービス移行前の `7769582` に[点滅修正](../phase-2-overlay/README.md)を適用した。

nh は差分プレビューを維持。`nh os switch` は初回が空き容量不足、容量確保後の 2 回目はビルド中に終了コード 143 で停止し、いずれも認証に進まなかった。稼働中の構成と次回起動の構成は変わっていない。

[README](../../README.md#インストール) に AI エージェント向けの導入依頼文を掲載。プロジェクトの URL と `main` の [install.md](../../install.md) のパスを照合した。

[README](../../README.md) に画面例と環境別の導入手順を掲載。認可サービスの要件と SSH の接続先登録を反映し、画像を含む内部リンクを確認した。Home Manager モジュールの検査が通過。隔離 Sway でプレビューを表示できたが、[入力領域の幅の検査 #105](https://github.com/T4ko0522/keyveil/issues/105) で失敗した。

[#73](https://github.com/T4ko0522/keyveil/issues/73) の [main の CI](https://github.com/T4ko0522/keyveil/actions/runs/52050090058/job/160950015800) で Nix の 7 組が成功し、通信断なく配布試験に到達した。Home Manager の隔離試験がループバック設定時の権限エラーで停止したため、CI では Ubuntu の AppArmor プロファイルが対象とする `/usr/bin/bwrap` を指定。ローカルでは Nix 版と Ubuntu 版で同じ試験が成功した。Ubuntu 26.04 ランナーでの完走は未確認。

`poc/` と `docs/poc/` だけの変更では[通常の CI](../../.github/workflows/ci.yml)を起動しない。Kani は手動実行のまま。PoC を除いた作業コピーで配布・モジュール試験 17 件と Debian 12 での AppImage 展開試験が成功した。セッション E2E は並行ビルド中に接続エラーが出たが、一時領域を tmpfs にして通過した。FUSE 起動は未確認。

[#98](https://github.com/T4ko0522/keyveil/issues/98) の修正で Pi と OpenCode のフックをビルド入力に加え、ローカルと [main の CI](https://github.com/T4ko0522/keyveil/actions/runs/52050090058/job/160939049100) で nh プラグインのビルドが成功した。

[CI の Clippy](https://github.com/T4ko0522/keyveil/actions/runs/51947315119/job/160611389376) が検出したフック設定の `unwrap()` を除去した。ファイル名のないパスを拒否する試験を含む 15 件と、本実装全体で同じ Clippy 検査が成功した。

[フォントの取得失敗 #73](https://github.com/T4ko0522/keyveil/issues/73#issuecomment-8093096915) を受け、IBM Plex Sans JP とライセンスに同じリビジョンの配布元を追加した。先頭 URL を無効にした Nix ビルドで、両方とも既存のハッシュで検証できた。Flake の評価と全 10 件の割り当て試験も成功した。

[ランナーの通信断 #73](https://github.com/T4ko0522/keyveil/issues/73) を受け、Flake の評価とビルドを分離。独立した Rust ビルド 6 件を別々のランナーに割り当てた。ローカルで全 10 件の割り当て、モジュール 2 件と AppImage ツールのビルド、配布試験 2 件が成功。

[分割直後の CI](https://github.com/T4ko0522/keyveil/actions/runs/51940255476) では nh がフォント取得時の HTTP 503 で失敗した。修正前の `f880427` での[再実行](https://github.com/T4ko0522/keyveil/actions/runs/51947315119)は Nix の 7 組中 6 組が成功。nh の失敗で[配布試験](https://github.com/T4ko0522/keyveil/actions/runs/51947315119/job/160621927371)は実行されなかった。以前の通信断の原因は未確定。

共通設定・診断、Unix ソケットの契約を実装。Rune を仕様の revision に固定し、CI を定義した。

本実装と PoC の Rune を `6e57ad7` に更新。Nix のソース取得と CLI ビルドを確認し、描画・認証の 149 件（2 件は対象外）と認証 PoC の 7 件が成功した。

[従来の CI](https://github.com/T4ko0522/keyveil/actions/runs/50480145733) は待ち時間込みで 13 分 26 秒。[並列化後の再計測](https://github.com/T4ko0522/keyveil/actions/runs/50535614520) は全 8 ジョブが成功し、9 分 52 秒。後続 6 ジョブで Nix ストアのキャッシュを復元した。最長はプレビューの 9 分 45 秒。

[ルートの README](../../README.md) にロゴと概要を掲載。ヘッダーはロゴの右に IBM Plex Sans Light で「Keyveil」を配置し、SVG の描画を確認した。

- [作業項目と完了条件](foundation.md)
- [関連する製品仕様](../../spec.md)

[CI の隔離 D-Bus 起動失敗 #42](https://github.com/T4ko0522/keyveil/issues/42) に対応。Polkit と公開状態の試験は専用のバス設定を指定し、ホストのセッション設定への依存を外した。対象 2 件はローカルで成功した。
