"""Bundle the local Qt screenshots in a self-contained page for remote viewing."""
import base64
from pathlib import Path
import sys

folder = Path(sys.argv[1])
shots = [
    ("sleep", "待机"), ("busy", "推理中 · Strata 512K"),
    ("loading", "模型加载"), ("ready", "就绪 · Basalt 1M"),
    ("framework", "框架列表"), ("dropdown", "模型列表"),
    ("options", "齿轮菜单 · Basalt 1M"), ("advanced", "右键齿轮 · 更多操作"),
    ("log", "终端不可用时复制命令"), ("implicit", "默认尺寸 · 340 × 168"),
    ("compact", "最小尺寸 · 280 × 140"), ("contexts", "上下文列表"),
    ("strata256", "选择 256K 后"), ("confirm", "停止确认"),
    ("wake", "点击唤醒"), ("first", "推理开始"), ("large", "放大 · 440 × 200"),
    ("offline", "尚未连接"), ("lost", "运行中断连"),
]
page = """<!doctype html>
<html lang="zh-CN"><meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>loqpal · Plasma 6 预览</title>
<style>
body{background:#f7f8fc;color:#192337;font:16px/1.6 system-ui,sans-serif;margin:4% auto;padding:0 4%;max-width:1120px}
h1{font-size:26px;margin:0}p{color:#47556b;margin:6px 0 24px}
main{display:grid;grid-template-columns:repeat(auto-fit,minmax(min(100%,410px),1fr));gap:24px}
figure{margin:0}img{width:100%;display:block;border-radius:12px}figcaption{margin:6px 0;font-weight:600}
</style>
<h1>loqpal · Plasma 6 部件预览</h1>
<p>本机离屏渲染，使用实际部件、模型目录和动画帧。常用尺寸为 352 × 176。深色背景用于衬托透明部件。服务状态、吞吐量和内存读数为演示数据。</p>
<main>"""
for name, label in shots:
    data = base64.b64encode((folder / f"{name}.png").read_bytes()).decode("ascii")
    page += f'<figure><img alt="{label}" src="data:image/png;base64,{data}"><figcaption>{label}</figcaption></figure>'
output = folder / "index.html"
output.write_text(page + "</main></html>", encoding="utf-8")
print(f"PASS Plasma offscreen preview · {output}")
