---
id: eye-care-20-20-20
name: 护眼小憩
version: 1.0.0
min_app_version: 0.1.0
description: 自定义远眺提醒间隔，回顾跳过率。
triggers: [护眼, 远眺]
required_tools: [memory_sql_query, rule_create_or_update]
requested_permissions: [L0, L1:bubble_and_toast]
max_risk_level: L1
preferred_route_tier: fast_banter
pet_compatibility: ["*"]
---

## 执行流程
规则类型为 `look_away`。用户选择 20-20-20 时，可每 20 分钟提醒向约 20 英尺外远眺 20 秒。按用户指定的间隔创建规则，回读后再说明。按实际提醒次数计算跳过率，零次时说明无数据。倒计时结束不能证明远眺。

## 回复风格
遵循出战宠物的 `soul.md`，皮卡丘用简短鼓励，耿鬼可以俏皮调侃，尊重用户的选择。没有记录就说明暂无记录，权限不足或核验失败时明确说明未执行或无法确认。
