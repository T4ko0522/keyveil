# デスクトップ認証の拡張

## GNOME Keyring

### 導入と復旧

Nix パッケージの `keyveil-keyring` はセッション D-Bus で GCR 4 の SystemPrompter として動作する。Home Manager の `services.keyveil.enable` と `services.keyveil.gnomeKeyring` を有効にする。後者は既定で無効。

既存のプロンプターが名前を所有していると起動を拒否する。切り替える場合は認証要求がないことを確認し、既存のプロンプターだけを停止して `systemctl --user start keyveil-keyring.service` を実行する。キーリングを保管するデーモンは停止しない。

戻すときは `systemctl --user stop keyveil-keyring.service` で名前を解放し、`gnomeKeyring` を無効にする。元の D-Bus 起動設定は変更しない。既存のプロンプターを手動で停止した場合は元の起動方法に戻す。

本体は GCR 4 とローカルの Unix ソケット上のセッションバスに対応する。秘密交換は GCR が担当する。追加のチェックボックスが必要な要求は、選択内容を確認できないため拒否する。

入力画面は GCR の初期化前に生成した専用プロセスから要求ごとに起動する。応答先は継承した通信路で渡し、コマンドラインから内部 UI や応答先を指定することはできない。

### 実装条件

- [x] 専用バスで `org.gnome.keyring.SystemPrompter` の登録・解除と競合時の所有者保持、停止後の再登録を確認する。
- [x] 送信元とコールバックの組で要求を識別し、解除・作成時の再入力・確認を分ける。[Phase 9 の入力処理](../phase-9-auth-ux/auth-ux.md)と表示権管理を使い、呼び出し元の消失やロックで失効した応答を破棄する。
- [x] [Home Manager の個別設定](../phase-6-desktop/desktop.md#home-manager-の個別設定)に既定で無効の連携を追加する。

### 本体の検証

[専用バスの結合試験](../../crates/credentials/tests/keyring_prompter.rs)で、登録直後の受付、同じコールバックパスを使う別の送信元からの操作拒否、要求元の切断、停止後の名前解放を確認した。常駐プロセスは GCR の複数モードを使い、要求ごとに別の UI プロセスを起動する。回答を渡す直前に表示権と要求の有効性を再確認する。

[隔離 Sway の試験](../../poc/desktop/tests/keyring_product.rs)では、再入力の不一致、模擬 logind によるロックと呼び出し元からの取消、その後の新しい要求を確認した。[確認画面](../../poc/desktop/tests/keyring_product/confirm.rs)の許可・拒否はクリックと GCR の応答が一致した。入力待ちの送信元を終了した後、次の確認要求に応答できた。

[GNOME Keyring 50](../../poc/desktop/tests/keyring_product/real_keyring.rs)では専用の保管先にキーリングを作成・ロックし、解除の取消後もロック状態が続くことと、再度の入力で同じキーリングが開くことを確認した。

登録交代は本体の停止後に試験用の所有者が名前を取得でき、競合時に本体が既存の名前を奪わず、解放後に再登録できることを確認した。実デスクトップの既存プロンプターは切り替えていない。

終了時に専用バスが要求元からの `UnknownMethod` 応答を拒否する[警告](https://github.com/T4ko0522/keyveil/issues/77)が残る。GCR 4.4.1 では要求元がコールバックを解除してから `StopPrompting` を送り、プロンプターがそのコールバックに `PromptDone` を通知する。試験では GCR の close は成功した。

再現には debug 版の `keyveild` と `keyveil-keyring`、Sway、grim、GCR 4、試験用の GNOME Keyring デーモンを使う。開発シェルで `KEYVEIL_GCR_LIBRARY` と `KEYVEIL_KEYRING_DAEMON` にそれぞれ共有ライブラリとデーモンの絶対パスを指定する。`TEST_BINARY` は最初のコマンドが出力する試験実行ファイルのパス。

```sh
cargo test -j1 --locked --manifest-path poc/Cargo.toml -p keyveil-desktop-poc --test keyring_product --no-run
cargo build -j1 --locked --manifest-path poc/Cargo.toml -p keyveil-poc-overlay --bin wayland
poc/target/debug/wayland "$TEST_BINARY" --credentials target/debug/keyveild product_creates_locks_cancels_and_unlocks_real_keyring
```

参考 bb-auth の [GCR を使った登録と終了](https://github.com/anthonyhab/bb-auth/blob/8dbe64985ce54ace1bb0d1de16decf69c655150e/src/keyring-prompter/main.c#L142-L165)、Psst の [要求と応答の型](https://github.com/phisch/psst/blob/851c599c599e1dbaba48c6336ff41971f210826e/crates/keyring-prompter/src/prompt.rs#L19-L48)、[送信元消失時の破棄](https://github.com/phisch/psst/blob/851c599c599e1dbaba48c6336ff41971f210826e/crates/keyring-prompter/src/prompter.rs#L30-L52)。

## 事前起動の評価

[P13 の計測](../poc/p13-performance/summary.md)では初回の透明なフレームと、内容が見えて操作できる時点を分けて評価する。

- [x] 実際の認証経路で、要求受付から表示権取得、初回提示、入力可能になるまでを区間別に測る。利用者の入力時間を除き、初回と連続要求を分ける。
- [ ] 起動処理が遅延の主因なら、秘密を受け取る前の初期化だけを先に行う方式と現行方式を同じ条件で比較する。中央値・ 95 パーセンタイル、待機時のメモリと CPU 使用率を記録する。

完了条件は、短縮できた区間と常駐負荷を根拠に採否を記録すること。採用には、[秘密入力の保護](../phase-8-security/security.md#秘密入力の保護)と要求ごとの分離を維持し、ロック・切断時の破棄と次の要求への復帰を確認できることが必要。

参考 Psst の [ダイアログの事前起動と補充](https://github.com/phisch/psst/blob/851c599c599e1dbaba48c6336ff41971f210826e/crates/keyring-prompter/src/main.rs#L44-L75)と [待機プロセスの生存確認](https://github.com/phisch/psst/blob/851c599c599e1dbaba48c6336ff41971f210826e/crates/polkit-agent/src/main.rs#L103-L137)。子プロセスとの秘密の受け渡しは採用対象に含めない。

## 採用判断

[専用バスの試験](../poc/p16-desktop-agents/implementation.md#systemprompter)で GCR 3 ・ 4 の秘密交換、送信元とコールバックの照合、失効後の拒否を確認した。[実キーリング](../poc/p16-desktop-agents/implementation.md#隔離した実キーリング)の作成・ロック・解除取消・解除にも成功した。

GCR の単一モードでは表示中の呼び出し元が消えると[次の要求が進まない](https://github.com/T4ko0522/keyveil/issues/60)。[複数モードの Rust PoC](../poc/p16-desktop-agents/implementation.md#要求を個別に受け付けるプロンプター)では両バージョンで要求を分離できた。

[隔離 Sway での Pinentry 計測](../poc/p13-performance/implementation.md#pinentry-経路)では、debug 版の試験プロセス起動から入力可能までの中央値は 474.47 ms だった。試験ハーネスを含む起動準備は 3.64 ms、初回提示後の入場から入力可能までは 386.01 ms。今回の条件では起動準備の占める時間が短いため事前起動を見送り、常駐方式との比較は行わなかった。
