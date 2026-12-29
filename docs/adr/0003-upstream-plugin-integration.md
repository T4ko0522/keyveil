# 認証ツールへのローカルパッチを維持する

## 状態

決定。今回は影響の確認にとどめ、実装と配布方法を維持する。上流への提案は行わない。

## 現状と影響

Nix と [AppImage のビルド](../../packaging/appimage/plugins.sh)では、次の外部ツール 3 件に同じパッチを適用する。nh は対象外。

- [age-plugin-yubikey](../../plugin/age/package.nix) は復号時に Keyveil を呼ぶ。無改変の上流版では PIN 要求を [age クライアント](https://github.com/str4d/age-plugin-yubikey/issues/154#issuecomment-1904788310) が扱い、Keyveil からタッチ待ちの開始と終了を判別できない。
- [yubico-piv-tool と OpenSC の pkcs11-tool](../../plugin/pkcs11/package.nix) は Keyveil の共有ライブラリを介して PIN 入力とタッチ通知を行う。無改変の上流版ではこの連携と、残り 1 回・ロックの通知を受けて Keyveil が入力を止める機能を失う。

## 再検討の条件

上流の更新時はパッチの適用と動作の再確認が必要になる。公開インターフェースで PIN 要求・取消やタッチ待ちを扱えるようになった時点で、ツールごとに廃止を再検討する。
