# PIV ・ PKCS#11 の PIN 入力とタッチ通知

Wayland セッションで使う。[実機での検証](../../docs/phase-6-desktop/hardware.md#認証経路)では PIV PIN の照合と PKCS#11 のログイン・一覧取得に成功した。鍵ごとの再認証は実機未確認。

[AppImage](../../prompts/distribution/appimage.md#任意のプラグイン) では `[plugins]` に `pkcs11.enable = true` を指定して適用する。[Home Manager](../../prompts/distribution/nixos.md#home-manager-の連携設定) では次の設定を有効にする。

```nix
services.keyveil = {
  enable = true;
  settings.plugins.pkcs11.enable = true;
};
```

`PATH` では同梱の `yubico-piv-tool` 2.7.3 と OpenSC 0.27.1 の `pkcs11-tool` が優先される。既存の PC/SC やトークンの設定はそのまま使う。他のアプリからの PKCS#11 呼び出しには適用されない。

| コマンド | Keyveil で入力するもの |
| --- | --- |
| `yubico-piv-tool -a verify-pin` | YubiKey の PIV PIN（6〜8 バイト） |
| `pkcs11-tool --login --list-objects` | トークンのユーザー PIN。署名・復号などで鍵ごとの再認証を求められた場合も入力できる |

`pkcs11-tool` で YubiKey の PIV を使うには、同梱の [YKCS11](https://developers.yubico.com/yubico-piv-tool/YKCS11/) を指定する。モジュールは PIN を受け取るため、信頼できるものだけを選ぶ。

```sh
# Nix
bin=$(dirname "$(readlink -f "$(command -v pkcs11-tool)")")
pkcs11-tool --module "$bin/../lib/keyveil/libykcs11.so" --login --list-objects
```

AppImage では `pkcs11-tool --module libykcs11.so --login --list-objects` で同梱版を使う。

明示的に渡した PIN、PIV の標準入力指定、機器側での認証、管理者用の入力、PIN の変更やロック解除は元のツールが扱う。Keyveil で取り消した場合や表示できない場合は端末で再入力を求めない。残り 1 回またはロックが通知されたときは入力を止める。

両コマンドで YubiKey の署名・復号を行う際、鍵のタッチ方針を取得できた場合だけ待機を推定する。`Always` は操作開始時、`Cached` は操作が 300 ミリ秒を超えた場合に案内する。PKCS#11 では YKCS11 が対象。通知を閉じても操作は続く。

PIN を送信したときと、タッチ案内中のカード操作が成功したときに青いチェックで「完了」と表示する。PIN の照合結果やコマンド全体の成否は元のコマンドで確認する。
