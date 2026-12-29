# age と agenix で YubiKey を使う

Wayland セッションで、YubiKey の identity を使った復号時に PIV PIN とタッチ待ちを Keyveil に表示する。変更前の配布版で [age 1.4.0 の復号を確認](../../docs/phase-6-desktop/hardware.md#認証経路)した。同じ画面でのタッチ待ちと agenix 経由は実機未確認。

[AppImage](../../prompts/distribution/appimage.md#任意のプラグイン) では `[plugins]` に `age.enable = true` を指定して適用する。[Home Manager](../../prompts/distribution/nixos.md#home-manager-の連携設定) では次の設定を有効にする。

```nix
services.keyveil = {
  enable = true;
  settings.plugins.age.enable = true;
};
```

適用後、`readlink -f "$(command -v age-plugin-yubikey)"` で `Keyveil` の同梱版が選ばれることを確認する。既存の age または rage、agenix、YubiKey の identity と PC/SC の設定をそのまま使う。GnuPG の Pinentry 設定は不要。

[agenix CLI](https://github.com/ryantm/agenix/blob/main/pkgs/agenix.sh) と [agenix-rekey](https://github.com/oddlama/agenix-rekey/blob/main/modules/agenix-rekey.nix) では、復号に使う age クライアントが `PATH` からこのプラグインを選ぶと連携する。agenix-rekey の `age.rekey.agePlugins` は既存の `PATH` より優先度が低い。別のプラグインが優先される環境や、ログイン前の自動復号は対象外。

[age-plugin-yubikey 0.6.0](https://github.com/str4d/age-plugin-yubikey/blob/v0.6.0/src/key.rs) が PIN を要求したときだけ入力画面を開く。取消や表示失敗時に端末で再入力を求めない。PIN 送信後は同じ画面で「処理中」に切り替え、スロットのポリシーとキャッシュに応じて「キーにタッチ」を表示する。PIN が不要でタッチが必要な場合はタッチ案内から始まる。案内を閉じても復号は続く。

カード操作が成功すると、表示中の画面が青いチェックの「完了」に切り替わる。ファイル全体の復号結果は元のコマンドで確認する。
