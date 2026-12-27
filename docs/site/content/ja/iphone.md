# iPhone と iPad の Caruspex

アプリは無料で、Apple の TestFlight でテスト中です。App Store にはまだありません。

[TestFlight で参加する](https://testflight.apple.com/join/R3R5avF2)

## 入手方法

1. Apple の無料アプリ [TestFlight](https://apps.apple.com/app/testflight/id899247664) をインストールします。Caruspex には iOS 15 以降が必要です。
2. 同じ端末で[招待リンク](https://testflight.apple.com/join/R3R5avF2)を開き、そこから Caruspex をインストールします。
3. Caruspex を起動します。内蔵のデモ車両はアダプターなしで使えます。

新しいバージョンは TestFlight で届きます。各テスト版は 90 日間使えます。

## 使えるアダプター

| 使える | 使えない |
|---|---|
| Bluetooth LE（例：Vgate iCar Pro BLE、OBDLink CX、Veepeak BLE） | クラシック Bluetooth：PIN 付きの安価なアダプター、OBDLink MX+ と LX |
| Wi-Fi アダプター | USB、KKL、ネットワークの各ケーブル |

iOS は Bluetooth とローカルネットワークの許可をそれぞれ一度ずつ尋ねます。アダプターに応じて、どちらか一方が必要です。

iOS の設定でアダプターをペアリングしないでください。Caruspex が自分で見つけます。ペアリングを求めるのは OBDLink CX だけです。

iPhone を使った実車での確認はまだ行われていません。うまくいかなかった場合も含めて、[テスト報告](https://github.com/SenseiIssei/Caruspex/issues/new?template=test-report.yml)は皆の助けになります。
