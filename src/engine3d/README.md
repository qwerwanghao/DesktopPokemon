# engine3d [V1-Must]

M8-A 默认使用皮卡丘 `pikachu`，另有耿鬼 `gengar` 和原创小熊猫枫糖 `maple`。三者通过 `createRig(petId)` 创建，模型、骨骼、表情图集和描边全部在本地生成。运行时无需加载模型文件或参考图。

- `types.ts` 维护 `IPetRig` 与资源包契约。`geometry.ts` 负责骨架、放样、蒙皮权重和焊接法线，各角色的绑定位置与曲面在对应的 `*Geometry.ts` 内。
- `Player` 负责动作、短时交互和六个技能的时序。`cast(skill)` 接受 `skills.ts` 中的技能 ID，播放中拒绝重入并返回 `false`。切换时先创建新角色，再释放旧角色。调用方持有渲染器和相机，销毁时分别调用 `player.dispose()` 与 `renderer.dispose()`。
- `npm run dev:preview3d` 打开独立预览。`npm run test:frontend` 覆盖三个角色。运行 `node scripts/capture-m8-gengar-screenshots.mjs` 重新生成[耿鬼证据包](../../bench/m8-gengar-visual-report.md)。运行 `node scripts/capture-m2-screenshots.mjs` 重新生成[皮卡丘证据包](../../bench/m2-pikachu-visual-report.md)。Windows 11 实测和人工签核另行记录。
