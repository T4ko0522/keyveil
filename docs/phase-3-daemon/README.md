# Phase 3　常駐処理とタッチ通知

Nix 版のタッチ待ち・抜き忘れ通知に [Keyveil のアイコン](../../assets/keyveil.svg)を指定した。隔離した mako ではアイコン名や SVG の指定だけでは表示されなかったため、同梱の PNG を `image-path` で渡す。NixOS 版と汎用 Linux 版の両方で、タッチ待ち通知にロゴが表示され、待機終了時と設定の再読み込みによる無効化時に消えることを確認した。

専用 D-Bus の模擬 logind と実デーモンで待機ファイルを開閉し、効果音と読み上げを個別に有効化した。`canberra-gtk-play` と `spd-say` ・ espeak-ng の各出力を、隔離 PulseAudio の null sink で確認した。英語の固定文言を使い、各出力でゼロ以外の音声データが得られた。ホストの音声デバイスは使っていない。

[昇格後の切断 #78](https://github.com/T4ko0522/keyveil/issues/78) と [SSH での中断 #81](https://github.com/T4ko0522/keyveil/issues/81) を修正。ローカルと SSH の AI Sudo で表示権が有効な間だけ、次のメッセージを最大 5 秒待つ。対象 19 件で失効・受信途中の停止や SSH へのローカル許可の未発行を確認した。

署名ラッパーへの OpenPGP 待機ヒント転送を追加。待機開始時に監視者が一つなら同じ接続へ送り、独立した待機通知を抑える。複数・監視者なしは従来の通知を使う。対象テストで割当の固定、期限、ロック時の終了を確認した。実カードは未検証。

通常 sudo の待機ファイルが正常に閉じた際に、青いチェックと「完了」を表示して退場する。タッチ・認証の成功は断定しない。ロック、設定変更、監視喪失ではチェックを出さず閉じる。正常な待機終了と通知フレームの対象テスト 4 件が成功した。実機は未検証。

[OpenPGP の待機通知](daemon.md#openpgp-のタッチ待機)を任意で有効にできる。[実カードでの署名](../poc/p07-touch/implementation.md#openpgp-の待機通知)で PIN 入力後の待機表示とタッチ後の消去を確認した。切断・設定変更と sudo の待機通知との共存は模擬検出器で検証した。

OpenPGP と SSH のタッチ待機用に表示権の種別を追加した。対話の対象テスト 5 件が通過。入力中は表示を維持し、送信後の処理中表示はタッチ待ちに、タッチ待ちは再入力に譲る。いずれも返却か切断を待って次を表示する。

Unix ソケット、表示権管理、クライアント、systemd user service と Home Manager モジュールを実装した。[実装と制約](daemon.md)

実機で [短時間ロック・サスペンド時の通知終了と復帰後の再表示防止](../poc/p12-session-lock/implementation.md#実機での短時間ロックとサスペンド)、[YubiKey の選択要求とタッチ応答、通常 sudo の待機通知](../poc/p07-touch/implementation.md) を確認した。

隔離した D-Bus で[短時間のロックとスリープの失効](../poc/p12-session-lock/implementation.md)を確認。状態購読、設定検証と再読み込みを隔離した CLI とデーモンで確認した。送信失敗後の再試行は模擬検証。

`nix develop -c cargo run --offline --manifest-path poc/Cargo.toml -p keyveil-daemon-poc --bin notifications -- target/debug/keyveild` で、一時 D-Bus の模擬通知サーバーと実 daemon を接続。待機 1 秒後の送信、終了時と reload による無効化時の同一 ID の取消、子プロセスの回収を確認した。実デスクトップへの送信は行っていない。

[配布用 unit の起動パス #25](https://github.com/T4ko0522/keyveil/issues/25) を修正。開発版 keyveild をビルド後、`nix develop -c cargo test --offline --manifest-path poc/Cargo.toml -p keyveil-daemon-poc --test unit -- --ignored` で配布処理の unit 部分を一時ディレクトリに適用し、絶対パスと systemd-analyze の検証が通った。ホストへの導入・起動は行っていない。

Home Manager の `services.keyveil.enable` と `installSkill` の全 4 組を、プロジェクトの既定パッケージと実モジュールで評価した。パッケージ・サービス・ Skill の有無と起動先が一致した。`nix develop -c cargo test --offline -p keyveil-distribution --test home_manager -- --ignored` はホストの設定を変更しない。

隔離した Sway 1.12 と mako 1.11.0 で待機通知を 2 回表示した。待機終了時と設定の再読み込みによる無効化時に、通知一覧が空になり画面が表示前と一致した。無効化後は待機を続けても 1.2 秒間再送されなかった。logind と通知バーは模擬し、ホストの画面は使用していない。 再実行時に 1 回失敗し、原因は特定できていない。検証箇所をエラーに追加し、観測の待ち時間上限を 8 秒から 15 秒に変更後、3 回連続で成功した。

```sh
nix shell nixpkgs#mako nixpkgs#sway-unwrapped nixpkgs#grim nixpkgs#dbus -c sh -c '
nix develop -c cargo run --locked --offline --manifest-path poc/Cargo.toml -p keyveil-daemon-poc --bin notifications -- --real target/debug/keyveild "$(command -v sway)" "$(command -v mako)" "$(command -v makoctl)" "$(command -v grim)" "$(command -v dbus-daemon)"
'
```

[隔離試験の判定 #31](https://github.com/T4ko0522/keyveil/issues/31) を調査。別の試験ディレクトリを文字列の前方一致で残存扱いする誤判定を再現し、削除済みを含め今回のディレクトリと配下だけを判定するよう修正した。修正前 10 回、修正後 5 回とも通知・消去・回収に成功し、初回の失敗と誤判定の因果関係は不明。

#31 の観測エラーと条件不成立には、通知表示、待機終了・ reload 後の消去、子プロセス・一時ディレクトリの回収などの段階名を追加した。対象テスト 4 件と Clippy が通過し、追加の隔離試験 5 回で表示・消去・無効化後の再送防止・回収がすべて成功した。初回の失敗は再現せず、原因は断定しない。再発時は段階名から切り分ける。

#31 の隔離試験に、起動後のロック・解除と経過時間の記録を追加した。対象テスト 5 件と Clippy が通過し、変更後の隔離試験 3 回で通知の表示・消去、再送防止、環境の回収を確認した。ロックと初回の失敗は再現しなかった。

[実機の選択要求](../poc/p07-touch/implementation.md#明示的な確認の通知)でタッチ後のチェック表示と通知終了を確認した。

効果音・読み上げ・デスクトップ通知の個別設定を実装。設定の既定値と指定値のテスト 1 件、通知の対象テスト 10 件が通過し、状態だけを渡した固定文言の送信、再読み込み、重複送信防止を確認した。隔離したデーモンで待機を 2 回発生させ、模擬コマンドに毎回固定引数だけが渡ることを確認した。利用条件と再生取消の制約は [実装と制約](daemon.md) に記載した。
