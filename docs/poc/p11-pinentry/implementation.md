# P11　Pinentry と残り試行回数の検証

1. 模擬 Assuan 会話で SETDESC、SETPROMPT、SETERROR、GETPIN、CONFIRM と取消を日英で再現する。
2. ユーザー PIN と管理者 PIN で残り 3 ・ 2 ・ 1 回、ロック、不明を試す。実機の試行回数は消費しない。

## 環境と実測

2026-12-19、`nix develop -c cargo test --manifest-path poc/Cargo.toml -p poc-credentials --lib --test transport` で 7 件成功。日英 2 種、PIN 3 種、回数 5 条件を模擬した。Rust 子プロセスのパイプで D の %25、OK、最後の 1 回と確認拒否の ERR を確認。SSH は模擬入力・確認拒否・通知の標準出力と終了状態を分離した。 [合格条件](summary.md)
