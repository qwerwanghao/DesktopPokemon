# 控制中心 [V1-Must]

日常页面包括伙伴、提醒、AI 与语音、记忆与性格。设置页提供桌面伙伴外观与交互、快捷对话、启动与更新、备份迁移与默认关闭的开发者模式。开发者模式包含 SQL 与审计、Skills 与 MCP、3D QA Lab、系统诊断与清除。

`App.tsx` 提供会话，`session.tsx` 负责可见性、刷新与请求状态。浏览器预览不执行原生操作。首页展台和实验室仅在相应页面可见时挂载，离开时销毁 WebGL 上下文。图鉴使用桌面接口切换内置伙伴，外部 GLB 只在展台预览。

`npm run test:frontend` 包含服务端渲染和轮询测试。安装了 `/usr/bin/google-chrome` 时还会在临时配置目录下执行 CDP 测试，使用模拟 IPC 和真实 Three.js 渲染。可设置 `M8_SCREENSHOTS` 指定输出目录，设置 `M8_PREVIEW_URL` 指向本机已构建的 Vite 预览根地址。
