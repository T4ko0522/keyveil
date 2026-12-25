# 本実装のエラー処理と OS 操作

`crates/` と `plugin/` の Rust ソースを対象に、テスト、検証専用コード、examples を除いて集計した。`unsafe` はブロックを数え、関数宣言、関数ポインタの型、属性は含めない。

| 対象 | `unwrap()` | `unsafe` ブロック |
| --- | ---: | ---: |
| コミット対象（`9e6ea3f` からの変化） | 66 → 0 | 76 → 18 |
| 着手時の未コミット変更を含む作業ツリー | 68 → 0 | 83 → 19 |

OS 操作を `rustix` に移し、core、agent、cli、daemon の本実装で `unsafe_code` を禁止した。残るブロックは認証ヘルパー、Wayland、PKCS#11 の FFI にある。CI では本実装のライブラリとバイナリに Clippy の `unwrap_used` と `expect_used` を適用する。

通知のロック破損時に [更新と破棄で二重に panic する問題](https://github.com/T4ko0522/keyveil/issues/58) を再現した。修正後は通知を消して停止する試験と、保留中の認証を取り消して後続の要求を拒否する試験が成功した。実機での認証は未検証。
