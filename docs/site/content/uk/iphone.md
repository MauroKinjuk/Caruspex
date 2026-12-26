# Caruspex на iPhone та iPad

Застосунок безкоштовний і перевіряється через TestFlight від Apple. В App Store його поки немає.

[Приєднатися в TestFlight](https://testflight.apple.com/join/R3R5avF2)

## Як установити

1. Установіть [TestFlight](https://apps.apple.com/app/testflight/id899247664), безкоштовний застосунок Apple. Для Caruspex потрібна iOS 15 або новіша.
2. Відкрийте [запрошення](https://testflight.apple.com/join/R3R5avF2) на тому самому пристрої та встановіть Caruspex звідти.
3. Запустіть Caruspex. Вбудоване демо-авто працює без адаптера.

Нові версії надходять через TestFlight. Кожна тестова версія працює 90 днів.

## Які адаптери підходять

| Працює | Не працює |
|---|---|
| Bluetooth LE, наприклад Vgate iCar Pro BLE, OBDLink CX, Veepeak BLE | Класичний Bluetooth: дешеві адаптери з PIN-кодом, OBDLink MX+ і LX |
| Адаптери Wi-Fi | Кабелі USB, KKL та мережеві |

iOS один раз запитає про Bluetooth і один раз про локальну мережу. Залежно від адаптера Caruspex потрібне одне з двох.

Не створюйте пару з адаптером у налаштуваннях iOS, Caruspex знайде його сам. Сполучення просить лише OBDLink CX.

З iPhone в автомобілі застосунок ще не пробували. [Звіт про перевірку](https://github.com/SenseiIssei/Caruspex/issues/new?template=test-report.yml) допоможе всім, навіть якщо щось не працює.
