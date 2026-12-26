# Caruspex na iPhonu a iPadu

Aplikace je zdarma a testuje se přes TestFlight od Applu. V App Storu zatím není.

[Připojit se v TestFlightu](https://testflight.apple.com/join/R3R5avF2)

## Jak ji získat

1. Nainstalujte si [TestFlight](https://apps.apple.com/app/testflight/id899247664), bezplatnou aplikaci od Applu. Caruspex potřebuje iOS 15 nebo novější.
2. Otevřete [pozvánku](https://testflight.apple.com/join/R3R5avF2) na stejném zařízení a nainstalujte Caruspex odtud.
3. Spusťte Caruspex. Vestavěné demo auto funguje bez adaptéru.

Nové verze přicházejí přes TestFlight. Každá testovací verze funguje 90 dní.

## Které adaptéry fungují

| Funguje | Nefunguje |
|---|---|
| Bluetooth LE, například Vgate iCar Pro BLE, OBDLink CX, Veepeak BLE | Klasické Bluetooth: levné zástrčky s PINem, OBDLink MX+ a LX |
| Adaptéry Wi-Fi | Kabely USB, KKL a síťové |

iOS se jednou zeptá na Bluetooth a jednou na místní síť. Podle adaptéru Caruspex potřebuje jedno z toho.

Nepárujte adaptér v nastavení iOS, Caruspex ho najde sám. O spárování žádá jen OBDLink CX.

Aplikace zatím nebyla vyzkoušena s iPhonem v autě. [Zpráva z testu](https://github.com/SenseiIssei/Caruspex/issues/new?template=test-report.yml) pomůže všem, i když něco nefunguje.
