# P14　ログと秘密情報の分離の検証

1. ダミー値で off と trace、履歴の有無、引数・作業場所・影響説明の全組み合わせを試す。journald の付加情報も確認する。
2. 同時記録、権限、30 日経過、50 MB 超過、容量不足、不正な履歴を模擬する。

## 環境と実測

2026-12-19、`nix develop -c cargo test --manifest-path poc/Cargo.toml -p poc-logging --lib` で 4 件成功。off ・ trace と履歴設定の 32 通り、12 並行書き込み、不正行、30 日境界、25 MB の説明 2 件で 50 MB を超えた時の古い行削除、0700 ・ 0600、リンク拒否を確認。 [合格条件](summary.md)

`nix develop -c cargo test -p keyveil-core -p keyveil-history --lib` で 6 診断レベルの模擬データグラムと、書き込み中の容量不足を検証した。旧ファイルを維持し、部分的な一時ファイルが残らなかった。実 journal は読み書きしていない。

[P12 の隔離環境](../p12-session-lock/implementation.md) で `keyveil logs --follow` が模擬 journalctl にユーザー単位、対象 unit、ページャー無効、追跡を指定することを確認した。
