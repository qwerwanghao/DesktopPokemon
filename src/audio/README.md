# audio [V1-Must]

`Synth` 在首次播放时按需创建 Web Audio 上下文。六个技能、摸头、喝水和抓包音效都由振荡器、滤波噪声及包络合成，无音频文件。浏览器禁止播放时保持静默。

舞台与 QA Lab 通过同源本地存储同步静音和音量。隐藏、勿扰、全屏、紧急解除及卸载会取消当前和等待恢复的音源。透明特效窗只绘制画面，避免重复发声。

用 `npm run test:frontend` 检查模拟 AudioContext 的调度与回收。用 `node scripts/capture-m8-gengar-screenshots.mjs` 检查 Chrome 的音源启动及静音。Windows 11 上的设备输出和热键恢复需另行实测。
