# P14　ログと秘密情報の分離の検証

1. ダミー値で off と trace、履歴の有無、引数・作業場所・影響説明の全組み合わせを試す。journald の付加情報も確認する。
2. 同時記録、権限、30 日経過、50 MB 超過、容量不足、不正な履歴を模擬する。

## 環境と実測

2026-12-19、`nix develop -c cargo test --manifest-path poc/Cargo.toml -p poc-logging --lib` で 4 件成功。off ・ trace と履歴設定の 32 通り、12 並行書き込み、不正行、30 日境界、25 MB の説明 2 件で 50 MB を超えた時の古い行削除、0700 ・ 0600、リンク拒否を確認。 [合格条件](summary.md)

`nix develop -c cargo test -p keyveil-core -p keyveil-history --lib` で 6 診断レベルの模擬データグラムと、書き込み中の容量不足を検証した。旧ファイルを維持し、部分的な一時ファイルが残らなかった。実 journal は読み書きしていない。

[P12 の隔離環境](../p12-session-lock/implementation.md) で `keyveil logs --follow` が模擬 journalctl にユーザー単位、対象 unit、ページャー無効、追跡を指定することを確認した。 現在は CLI の単体テストで、ビルド時に指定した journalctl の絶対パスと、追跡あり・なしの両方の引数を確認する。

2026-12-20、`nix develop -c cargo run --offline --manifest-path poc/Cargo.toml -p keyveil-daemon-poc --bin journal -- target/debug/keyveild target/debug/keyveil "$(command -v journalctl)"` を実行。隔離した HOME と実行時ディレクトリでロック状態の daemon に模擬要求を送り、専用 PID ・識別子・開始時刻で実 journal を絞った。

2 回とも off は 0 件、trace は拒否 2 件と切断 2 件。実行ファイル・起動引数・ UID ・ GID ・ systemd の所属情報を含む付加フィールドを確認し、ダミーマーカーの混入はなかった。表示権は付与されず、認証とコマンド実行は行っていない。

変更計画を含む要求でも再検証し、計画内のダミー値が journal と受付・終了の履歴 2 件のどちらにも含まれないことを確認した。

同じコマンドで一時 D-Bus と模擬 logind ・ loginctl を使った受理経路も検証した。Interaction と Notification の完了、取消後の返却、切断後の次要求への移譲を確認。off は 0 件、trace は受理 4、返却 3、取消 1、拒否 1、切断 6 の計 15 件。全フィールドにダミー値の混入はなかった。実認証と実コマンドの履歴は対象外。
