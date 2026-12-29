# 常駐処理とタッチ通知

## 実装

`keyveil-daemon` は要求を接続番号と要求 ID に結び付ける。接続ごとに要求は一件、ローカルの AI Sudo は全体で一件に制限する。期限・取消・ロックで表示権を失効させ、返却確認または切断後にだけ次の要求へ移譲する。ロックで待機列を破棄し、解除で復帰させない。

`keyveild` は `$XDG_RUNTIME_DIR/keyveil/daemon.sock` を利用する。親ディレクトリの所有者・権限・シンボリックリンクを確認し、ディレクトリ 0700、ソケット 0600、SO_PEERCRED で同一 UID を確認する。既存ソケットは削除せず起動を拒否する。systemd 起動では RuntimeDirectory により停止時のソケット除去を委ねる。異常終了で残ったソケットは、プロセス停止確認後に所有ユーザーが除去する。

IPC は JSON Lines、最大 8192 バイト。秘密や実行コマンドを持たない。クライアントは `Client::connect` と `send` で要求・ poll ・取消・返却を行い、1 秒未満の間隔で poll する。接続断や失効ではアダプター側が即座に画面・入力を破棄する。

デーモンは無通信が 1 秒続くと切断する。表示権を取得した `AgentSudo` と `SshSudo` が次のメッセージを送るまでに限り、1 秒ごとに同じ要求の表示権が有効か確認しながら最大 5 秒待つ。受信途中の停止、接続断、ロック、期限切れにはこの猶予を適用しない。

SSH 先での昇格を確認する `SshSudo` は、通常の入力要求と同様にタッチ待ちより表示を優先する。ローカルの昇格許可を発行するのは `AgentSudo` だけ。

logind の対象セッションで Lock、LockedHint、Active の変更を購読し、通知時に既存要求を失効させる。スリープ中と購読切断中は新規要求を拒否する。1 秒ごとと通知後に system bus で対象セッションの Active と LockedHint を照会する。セッション ID が未設定の場合や 500 ms 以内に取得できない場合もロックとして扱う。

タッチの純粋関数は要求 ID が一致する明示的な Confirmed イベントだけを認める。待機終了を成功・タッチへ変換しない。`WaitingFile` は inotify による待機ファイルの開閉監視を提供する。開閉を Waiting/Ended に変換し、削除・移動・監視喪失はエラーとする。設定の `[touch] waiting_file` に指定したファイルだけを監視し、同じインストール先の `keyveil notify` を起動する。通知の引数や標準入力に公開文脈・秘密は渡さない。待機ファイルの正常な close では標準入力に `ended` を送り、青いチェックと「完了」を 800 ms 表示してから 220 ms で退場する。タッチ・認証成功は断定しない。ロック・設定変更・観測喪失では EOF だけを送り、チェックを出さず閉じる。子プロセスは監視ループ外で回収し、1.5 秒で終了しなければ停止する。監視開始前から開いているファイルは検出できない。本人所有の通常ファイルに加え、`/run/user/<UID>/pam-u2f-authpending` に限り、root 所有でグループ・その他に書き込み権限のない通常ファイルも許可する。外部から送信されたイベントの認証機能も提供しない。

配布時に `systemd/keyveild.service` の起動先をパッケージ内の絶対パスに置換する。Home Manager はその unit をユーザー設定と graphical-session.target の起動対象に登録する。

## OpenPGP のタッチ待機

署名ラッパーは専用接続で `WatchOpenPgp` を送る。検出器が有効でセッションがロックされていなければ `Idle`、割り当てられた待機中は `OpenPgpWaiting`、無効・ロック中は `Rejected` を返す。待機開始時に過去 2 秒以内の監視者が一つだけなら、その接続にヒントを固定して独立通知を抑える。途中の登録や監視者の減少で割り当て直さない。接続は 1 秒の読み取り期限を持ち、切断時は監視登録を消す。検出器の情報には要求 ID がなく、転送はタッチや署名成功の証拠にはならない。署名結果はラッパー自身が確認する。

`[touch]` の `openpgp_detector = true` で [yubikey-touch-detector の Unix ソケット](https://github.com/max-baz/yubikey-touch-detector#notifierunix_socket)を購読する。既定は無効。接続先は `$XDG_RUNTIME_DIR/yubikey-touch-detector.socket` に固定し、同一 UID の相手から 5 バイト単位で読み取る。切断や不正なフレームで待機を破棄し、1 秒後に再接続を試す。

転送先が決まらない場合は `GPG_1` で `keyveil notify --openpgp` を起動し、`GPG_0`、ロック、設定の無効化、120 秒の期限で閉じる。U2F と HMAC の信号は[検出器の種類別に管理](../phase-9-auth-ux/auth-ux.md#タッチ通知の検証)するが、通知の表示や署名側への転送には使わない。

## 状態購読と設定

`keyveil status --watch --json` は初回と変更時に `state`（状態）、`kind`（要求種別）、`queued`（後続件数）、`elapsed_ms`（経過時間を秒単位で切り捨てたミリ秒値）を返す。購読接続は操作を受け付けない。未配信が 32 件を超えた購読は終了し、再接続時に現在値を返す。

`keyveil config check` は設定を検証する。ファイルがなければ既定値を使う。`keyveil reload` はデーモンのログレベル、待機ファイル、通知条件を再読み込みする。設定や監視の準備に失敗すると旧設定を保つ。進行中の AI Sudo は起動時に読み込んだ認証条件を使い続ける。

`[notifications]` の `waiting_after_seconds` はタッチ待機、`key_left_after_seconds` はキーの接続が続いてから通知するまでの秒数。正の整数で指定し、省略時は無効。USB の Yubico ベンダー ID を調べ、個体は識別しない。待機終了、最後のキーの抜去で各通知を取り消し、ロック時は両方を取り消す。

`[notifications]` の `desktop`（既定 true）、`sound`、`speech`（既定 false）で出力先を個別に選ぶ。効果音は `canberra-gtk-play`、読み上げは `spd-say` を PATH から起動するため、利用時は別途導入する。[効果音のイベント指定](https://manpages.ubuntu.com/manpages/bionic/man1/canberra-gtk-play.1.html)と[読み上げ](https://manpages.debian.org/bookworm/speech-dispatcher/spd-say.1)は待機・抜き忘れの固定文言だけを使う。音声は各状態の開始時、または状態が続いている間に出力を有効化したときに一回送信する。送信後の再生取消は行わない。無効化後は新たに送信しない。出力の失敗は認証処理に影響せず、音声の再試行は行わない。通知用スレッドは外部コマンドを最大 2 秒で停止する。

デスクトップ通知には [suppress-sound](https://specifications.freedesktop.org/notification/latest-single/) を指定し、通知サーバー側の効果音を抑制する。対応しないサーバーでは抑制を保証できない。

## 検証

2026-12-19、Nix 開発環境で `cargo test -p keyveil-daemon` を実行し、ライブラリ 8 件と daemon のソケット・ログ・子プロセス検証 3 件が成功。要求所有者、重複、期限、ロック、待機消失、フレーム上限、切断解放を確認。接続内の要求上限は失敗を確認してから実装した。

`poc/daemon` の限定テスト 3 件も成功。試験用ファイルの開閉、Unix ソケット往復、ロック解除後の失効維持を確認した。

実機の観測は [P12](../poc/p12-session-lock/implementation.md) に記録した。ロックと表示権返却の厳密な順序は未検証。

レビュー後、別 ID の取消が待機要求を消さない回帰テストを失敗確認して修正した。診断は状態変化だけを対象とし、poll の反復・待機を Released と記録しない。経過時間は単調時計で取得する。非特権の cat 子プロセスを stdin EOF で終了できることも確認した。

2026-12-19、実機のアクティブな未ロックセッションで、一時設定と専用の実行時ディレクトリを使って開発版 keyveild を起動した。Rust で試験ファイルを 2 回開閉し、各回で Niri の Keyveil レイヤーが開いている間に現れ、閉じた後に消えた。[P07](../poc/p07-touch/implementation.md) で通常の sudo による待機通知も確認した。ホストの認証設定とサービスは変更していない。

同一 UID の境界を自前の一時ソケットと別の試験プロセスで確認した。クライアントは同一 UID の keyveild 以外の試験プロセスによる応答を受け入れるため、SO_PEERCRED は daemon の実行ファイルを保証しない。要求 ID を知っていても別の接続番号から取消・返却・入力確定はできず、所有接続の表示権は維持された。検証は `nix develop -c cargo test --locked --offline -p keyveil-daemon --test uid_boundary`。同一 UID のプロセス自体は信頼境界内にあり、そのプロセスによるファイル変更・プロセス操作への耐性は保証しない。

[タッチ確認 #35](https://github.com/T4ko0522/keyveil/issues/35) を実装。FIDO 2.1 の選択要求を発行するクライアントは SelectionNotification にそのチャネルの応答を渡す。UPNEEDED 後の同一チャネルの成功時だけ、専用の標準入力から `keyveil notify --request-id ID` に `confirmed ID` を 1 行送る。別 ID ・不完全な入力・ EOF ではチェックを出さない。通常の pam-u2f の待機ファイルからは確認できない。

#35 の選択応答と CLI の確認入力を対象テスト各 1 件で再確認した。実機での確認表示は今回未検証。

[失効診断 #33](https://github.com/T4ko0522/keyveil/issues/33) を修正。表示権を失効させた最初の理由を保持し、期限切れ・ロック・取消を区別する。後続の期限切れや poll で理由が変わらず、重複記録しないことをテストした。 再検証で対象 3 件が通過した。
