import csv
import functools
import http.server
import io
import json
import pathlib
import shutil
import subprocess
import threading
import time
from PIL import Image
from selenium import webdriver
from selenium.webdriver.chrome.service import Service
from selenium.webdriver.support.ui import WebDriverWait

out = pathlib.Path("evidence").resolve()
out.mkdir(exist_ok=True)
handler = functools.partial(http.server.SimpleHTTPRequestHandler, directory="dist/web")
server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), handler)
threading.Thread(target=server.serve_forever, daemon=True).start()
options = webdriver.ChromeOptions()
for flag in ("--kiosk-printing", "--no-first-run", "--force-device-scale-factor=1", "--window-size=1280,950", "--use-angle=swiftshader", "--enable-unsafe-swiftshader"):
    options.add_argument(flag)
options.add_experimental_option("prefs", {"savefile.default_directory": str(out), "download.default_directory": str(out),
    "printing.print_preview_sticky_settings.appState": json.dumps({"version":2, "recentDestinations":[{"id":"Save as PDF","origin":"local"}],"selectedDestinationId":"Save as PDF"})})
options.set_capability("goog:loggingPrefs", {"browser":"ALL"})
chrome = shutil.which("google-chrome")
chromedriver = shutil.which("chromedriver")
assert chrome and chromedriver, "the hosted image must provide a matching Chrome and chromedriver"
options.binary_location = chrome
with webdriver.Chrome(service=Service(chromedriver), options=options) as driver:
    driver.set_script_timeout(40)
    def call(method, params):
        result = driver.execute_async_script("""
            const [method, params, done] = arguments;
            figcraft.request(method, params).then(value=>done({value}), error=>done({error:String(error)}));
        """, method, params)
        assert "error" not in result, result
        return result.get("value")
    def click_word(word, name):
        screenshot=out/(name+".png")
        driver.save_screenshot(str(screenshot))
        im=Image.open(screenshot)
        scaled=out/(name+"-ocr.png")
        im.resize((im.width*2,im.height*2)).save(scaled)
        tsv=subprocess.check_output(["tesseract",str(scaled),"stdout","--psm","11","tsv"],text=True)
        words=list(csv.DictReader(io.StringIO(tsv), delimiter=chr(9)))
        matches=[w for w in words if w["text"].lower()==word]
        assert matches, [w["text"] for w in words if w["text"]]
        w=max(matches,key=lambda w:int(w["top"]))
        x=(int(w["left"])+int(w["width"])/2)/2
        y=(int(w["top"])+int(w["height"])/2)/2
        for kind in ("mousePressed","mouseReleased"):
            driver.execute_cdp_cmd("Input.dispatchMouseEvent", {"type":kind,"x":x,"y":y,"button":"left","clickCount":1})
        time.sleep(0.7)
    try:
        driver.get(f"http://127.0.0.1:{server.server_port}/?webgl&control")
        WebDriverWait(driver,90).until(lambda d:d.execute_script("return !!window.figcraft"))
        call("ui.set", {"home":False})
        for x,color in ((0,"#ff0000"),(300,"#0000ff")):
            params={"x":x,"y":0,"width":200,"height":120,"props":{"fill":color}}
            result=driver.execute_async_script("const [p,done]=arguments; figcraft.execute('frame.create',p).then(r=>done({r}),e=>done({error:String(e)}))",params)
            assert "error" not in result,result
        call("ui.menu.invoke", {"id":"file.print"})
        time.sleep(1)
        click_word("selected","select-frames")
        click_word("print","print-frame")
        def completed(d):
            files=list(out.glob("*.pdf"))
            return files[0] if len(files)==1 and b"%%EOF" in files[0].read_bytes()[-128:] else False
        pdf=WebDriverWait(driver,75).until(completed)
        assert subprocess.check_output(["qpdf","--show-npages",str(pdf)],text=True).strip()=="1"
        subprocess.run(["pdftoppm","-r","72","-singlefile","-png",str(pdf),str(out/"selected-output")],check=True)
        rgb=Image.open(out/"selected-output.png").convert("RGB")
        blue=sum(b>170 and r<65 and g<65 for r,g,b in rgb.getdata())
        red=sum(r>170 and b<65 and g<65 for r,g,b in rgb.getdata())
        assert blue>500 and red==0,(blue,red)
        print("Selected-frame output:",pdf.name,rgb.size,"blue pixels",blue,"red pixels",red)
    finally:
        driver.save_screenshot(str(out/"last-window.png"))
        (out/"browser.json").write_text(json.dumps(driver.get_log("browser"),indent=2))
server.shutdown()
