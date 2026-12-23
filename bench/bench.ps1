$ErrorActionPreference='Stop'
Add-Type -AssemblyName System.Drawing
Add-Type -AssemblyName System.Runtime.WindowsRuntime
[void][Windows.Media.Ocr.OcrEngine,Windows.Foundation,ContentType=WindowsRuntime]
[void][Windows.Graphics.Imaging.BitmapDecoder,Windows.Foundation,ContentType=WindowsRuntime]
[void][Windows.Graphics.Imaging.SoftwareBitmap,Windows.Foundation,ContentType=WindowsRuntime]
[void][Windows.Storage.Streams.RandomAccessStream,Windows.Foundation,ContentType=WindowsRuntime]
$asTask=([System.WindowsRuntimeSystemExtensions].GetMethods()|?{$_.Name -eq 'AsTask' -and $_.GetParameters().Count -eq 1 -and $_.GetParameters()[0].ParameterType.Name -eq 'IAsyncOperation`1'})[0]
function Await($op,$t){$k=$asTask.MakeGenericMethod($t).Invoke($null,@($op));$k.Wait()|Out-Null;$k.Result}
"max dimension: $([Windows.Media.Ocr.OcrEngine]::MaxImageDimension)"
"languages: $(([Windows.Media.Ocr.OcrEngine]::AvailableRecognizerLanguages|%{$_.LanguageTag}) -join ',')"
$engine=[Windows.Media.Ocr.OcrEngine]::TryCreateFromUserProfileLanguages()
if(!$engine){throw 'no OCR engine'}
New-Item -ItemType Directory -Force out|Out-Null
$texts='Gold: 1,234','HP 73/100','Inventory full','99%','7','42','-15','3.14','12:45','Level 8','Connection lost','OK','$1,299.50','Save changes?','0','Wave 101'
$fonts='Segoe UI','Consolas','Arial','Tahoma'
$sizes=12,14,16,20,28
$themes=@(@('light','White','Black'),@('dark','#202020','#E8E8E8'),@('game','#7A1F1F','#FFE066'))
function Render($text,$font,$px,$bg,$fg,$hint){
  $f=New-Object Drawing.Font($font,[single]$px,[Drawing.FontStyle]::Regular,[Drawing.GraphicsUnit]::Pixel)
  $probe=New-Object Drawing.Bitmap 1,1;$g=[Drawing.Graphics]::FromImage($probe);$s=$g.MeasureString($text,$f);$g.Dispose()
  $b=New-Object Drawing.Bitmap ([int]$s.Width+8),([int]$s.Height+6),([Drawing.Imaging.PixelFormat]::Format32bppArgb)
  $g=[Drawing.Graphics]::FromImage($b);$g.Clear([Drawing.ColorTranslator]::FromHtml($bg));$g.TextRenderingHint=$hint
  $g.DrawString($text,$f,(New-Object Drawing.SolidBrush([Drawing.ColorTranslator]::FromHtml($fg))),4,3);$g.Dispose();$b}
function Scale($b,$k,$pad){
  $o=New-Object Drawing.Bitmap ($b.Width*$k+2*$pad),($b.Height*$k+2*$pad),([Drawing.Imaging.PixelFormat]::Format32bppArgb)
  $g=[Drawing.Graphics]::FromImage($o);$g.Clear($b.GetPixel(0,0));$g.InterpolationMode='HighQualityBicubic';$g.PixelOffsetMode='HighQuality'
  $a=New-Object Drawing.Imaging.ImageAttributes;$a.SetWrapMode('TileFlipXY')
  $g.DrawImage($b,(New-Object Drawing.Rectangle $pad,$pad,($b.Width*$k),($b.Height*$k)),0,0,$b.Width,$b.Height,'Pixel',$a);$g.Dispose();$o}
function Ocr($b){
  $m=New-Object IO.MemoryStream;$b.Save($m,[Drawing.Imaging.ImageFormat]::Bmp);$m.Position=0
  $r=[System.IO.WindowsRuntimeStreamExtensions]::AsRandomAccessStream($m)
  $d=Await ([Windows.Graphics.Imaging.BitmapDecoder]::CreateAsync($r)) ([Windows.Graphics.Imaging.BitmapDecoder])
  $s=Await ($d.GetSoftwareBitmapAsync()) ([Windows.Graphics.Imaging.SoftwareBitmap])
  (Await ($engine.RecognizeAsync($s)) ([Windows.Media.Ocr.OcrResult])).Text}
$variants=@(@('x1',1,0),@('x1pad',1,24),@('x2pad',2,24),@('x3pad',3,24),@('x4pad',4,24))
$rows=New-Object Collections.Generic.List[object];$time=@{};$n=0
foreach($font in $fonts){foreach($px in $sizes){foreach($t in $themes){foreach($text in $texts){
  $hint=if($n%2){'ClearTypeGridFit'}else{'AntiAliasGridFit'}
  $b=Render $text $font $px $t[1] $t[2] $hint
  $file="$('{0:d4}' -f $n).png";$b.Save("$pwd/out/$file")
  $row=[ordered]@{file=$file;text=$text;font=$font;px=$px;theme=$t[0];hint=$hint}
  foreach($v in $variants){$i=if($v[1] -eq 1 -and $v[2] -eq 0){$b}else{Scale $b $v[1] $v[2]};if($v[0] -eq 'x3pad'){$i.Save("$pwd/out/x3_$file")}
    $w=[Diagnostics.Stopwatch]::StartNew();$row[$v[0]]=Ocr $i;$time[$v[0]]+=$w.Elapsed.TotalMilliseconds}
  $rows.Add([pscustomobject]$row);$n++}}}}
$rows|ConvertTo-Json|Set-Content -Encoding utf8 out/results.json
"images: $n";$time.GetEnumerator()|%{"$($_.Key) mean ms $([math]::Round($_.Value/$n,1))"}
