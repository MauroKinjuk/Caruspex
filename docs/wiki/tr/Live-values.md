<!-- en: 2f2fc4c8 -->
# Canlı değerler

## Sayfa

**Canlı değerler** (Profesyonel mod), sensörlerin şu anda ölçtüklerini gösterir. Caruspex araca hangi değerlere sahip
olduğunu sorar, böylece yalnızca aracınızın sunduklarını görürsünüz.

<img src="../screenshot-live.png" alt="Grafikle canlı değerler" width="800">

- Tek bir grafikte çizmek için değerleri işaretleyin, gerisini arayın veya süzün.
- Her değerin en düşük, ortalama ve en yüksek değeri vardır.
- **Kendi uyarı sınırlarınız**: bir değer sınırı aşınca, her sayfada bir mesaj çıkar, isterseniz sesli.
- **Son dakikaları kaydet**, hiçbir kayıt çalışmıyor olsa bile geriye dönük olarak on dakikaya kadarını saklar.
- **Kaydı kaydet** değerleri, **Değer listesini kaydet** ise aracın hangi değerleri sunduğunu kaydeder.
- Aynı anda ne kadar az değer, o kadar hızlı ölçüm. K-hattındaki araçlar doğası gereği yavaştır.

## Üretici değerleri

Standart değerlerin yanında tek tek marka ve modeller için paketler vardır; örneğin yağ sıcaklığı, lastik basıncı veya akü
hücreleri. Çoğu özgür OBDb projesinden gelir ve aracınız tanındığında kendiliğinden önerilir.

Bazı motorlar birkaç değeri yalnızca *genişletilmiş teşhis oturumunda* verir. Profesyonel modda Caruspex bu oturumu
yalnızca o değerleri okumak için açar, bunları **Oturum 03** ile işaretler ve sonra geri döner. Ayarlardan kapatılabilir.

Torque uygulamasının CSV biçiminde bir liste de yükleyebilirsiniz. Caruspex yalnızca **okuyan** satırları ve yalnızca
alışılmış teşhis adreslerine gönderir. Diğer satırları atlar ve nedenini söyler.

Böyle bir liste koşullu formüller, metinler, toplamlar ve ortalamalar içerebilir, bkz. [Equations](../equations.md)
(İngilizce). Bir nokta tablosu, düzensiz okuyan bir sensörü düzeltir, örneğin yakıt deposundakini. Zamanla toplayan veya
yumuşatan bir değerde, bu aracın bir sonraki ölçümünde oradan devam edip etmeyeceğini siz seçersiniz.

Böyle bir değerin yanındaki düğme onu bu araç için ayarlar: tamamen kapatın, her ölçümde birlikte okuyun ya da standart
değer olarak kullanın. Aracınız yakıt seviyesini alışılmış yoldan vermiyorsa kutuyu, panoları ve yol bilgisayarını kendi
değeriniz doldurur. Başkalarından hesaplanan bir değer onları kendiliğinden okur.

## Panolar

Kendi gösterge takımlarınız, araç başına en fazla altı pano. Her değer bir sayı, yuvarlak bir gösterge, bir çubuk veya
geçmişinin çizgisi olabilir. Araçtan yalnızca ekranda olanlar sorulur.

## Sürüş modu

Bir bakışta okunacak büyük değerler. 30 saniyede bir yeni arızaları izleyebilir ve uyarıları cihazın sesiyle okuyabilir.
Ön cam görünümü, gece gösterge panelinin üstüne konan bir telefon için görüntüyü aynalar.

> Park halindeyken hazırlayın. Bir yolcu kullanabilir, sürücü asla.

## Diğer ölçüm sayfaları

| Sayfa | Ne yapar |
|---|---|
| Yolculuk bilgisayarı | mesafe, tüketim, maliyet ve sürüş tarzı; yolculuk garajda saklanır |
| Güç | 0'dan 100 km/h'ye, 80'den 120 km/h'ye, 0'dan 60 mph'ye süreler, çeyrek mil ve frenleme, yalnızca trafiğe kapalı yollarda |
| Sürüşleri karşılaştır | kaydedilmiş bir sürüşü en düşük ve en yüksek değerleriyle gösterir veya iki sürüşü üst üste koyar, örneğin onarım öncesi ve sonrası |
| İstatistikler | süren ölçümün en düşük, ortalama ve en yüksek değerleri |

Aracın kendisinin bildirmediği tüketim, hava kütlesinden hesaplanır ve yalnızca bir tahmindir.
