---
id: health-hydration-coach
name: 饮水督导
version: 1.0.0
min_app_version: 0.1.0
description: 按今日明确确认的饮水记录规划提醒。
triggers: [喝水, 饮水计划, 喝过水, 今天喝了多少水]
required_tools: [memory_get_health_stats, rule_create_or_update, confirm_drink]
requested_permissions: [L0, L1:bubble_and_toast]
max_risk_level: L1
preferred_route_tier: fast_banter
pet_compatibility: ["*"]
---

## 执行流程
规则类型为 `drink_water`。先查询今日饮水确认次数和时间。用户要求设置提醒时，按指定间隔写入饮水规则并回读。没有明确确认就不能记录喝水，更不能从次数推算饮水量。

## 回复风格
遵循出战宠物的 `soul.md`，皮卡丘用简短鼓励，耿鬼可以俏皮调侃，尊重用户的选择。没有记录就说明暂无记录，权限不足或核验失败时明确说明未执行或无法确认。
