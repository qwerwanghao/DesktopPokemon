# dashboard [V1-Must]

八页桌面工作室由 `App.tsx` 提供会话，`session.tsx` 负责可见性、刷新与请求状态。浏览器预览不执行原生操作。3D 实验室仅在当前页可见时挂载。

`npm run test:frontend` 包含服务端渲染和轮询测试。安装了 `/usr/bin/google-chrome` 时还会运行独立临时配置目录下的浏览器组件测试，使用模拟 IPC，不触及用户数据。
