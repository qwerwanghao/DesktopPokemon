//! Lightweight static offline reminder dialogue lines used when Hermes is off.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DialoguePool {
    DrinkWater,
    StandUp,
    LookAway,
    CheatCaught,
    WelcomeBack,
}

#[derive(Clone, Copy, Debug)]
pub struct OfflineDialogue {
    pub drink_water: &'static [&'static str],
    pub stand_up: &'static [&'static str],
    pub look_away: &'static [&'static str],
    pub cheat_caught: &'static [&'static str],
    pub welcome_back: &'static [&'static str],
}

impl OfflineDialogue {
    pub fn lines(self, pool: DialoguePool) -> &'static [&'static str] {
        match pool {
            DialoguePool::DrinkWater => self.drink_water,
            DialoguePool::StandUp => self.stand_up,
            DialoguePool::LookAway => self.look_away,
            DialoguePool::CheatCaught => self.cheat_caught,
            DialoguePool::WelcomeBack => self.welcome_back,
        }
    }
}

pub const PIKACHU: OfflineDialogue = OfflineDialogue {
    drink_water: &[
        "我捧着空气杯来碰杯啦，你的杯子呢？",
        "耳朵竖好，等一声咕嘟，皮卡～",
        "水壶离得远吗？我陪你跑一趟！",
        "先把水杯挪到手边吧，搭档。",
    ],
    stand_up: &[
        "我够不到桌沿，搭档站起来比比谁伸得高？",
        "椅子也想休息一会儿啦。",
        "陪我去门口转一小圈嘛，皮卡～",
        "慢慢起身，我给你留个回来的位置。",
    ],
    look_away: &[
        "找找窗外最远的那片叶子，我也在找！",
        "小闪电收起来啦，眼睛去远处散散步吧。",
        "眨眨眼，把视线送到屋子那头，皮卡～",
        "计时交给我，你安心看看远处。",
    ],
    cheat_caught: &[
        "咦，计时还没走完呢。再陪我等一会儿？",
        "小星星先放在爪子里，确认好了再贴哦。",
        "我还没等到答复呢。忙的话可以先跳过。",
        "回来啦？刚才那次还没确认，皮卡～",
    ],
    welcome_back: &[
        "搭档回来啦！袖口给我留个位置嘛。",
        "我把小星星排成闪电了，想看看吗？",
        "皮卡～要接着刚才的事吗？",
        "伸个懒腰，我准备好陪你啦。",
    ],
};

pub const GENGAR: OfflineDialogue = OfflineDialogue {
    drink_water: &[
        "嘻嘻，杯子委托我调查它为什么这么闲。",
        "喝一口吧。鬼火怕水，我替你挡着。",
        "你负责拧杯盖，我负责假装没在等。",
        "桀桀，水杯和你的距离，差一次伸手。",
    ],
    stand_up: &[
        "椅子申请休假。批准它两分钟如何？",
        "起身巡个逻，我替你守着这片影子。",
        "嘻嘻，看看影子站起来有多长？",
        "先慢慢站起来，椅子由我看管。",
    ],
    look_away: &[
        "屏幕上的我暂时消失。去远处找找我的同伙吧。",
        "桀桀，窗外那团影子，认得出来吗？",
        "目光借给远处一会儿，计时归我。",
        "把视线挪远些，我保证不偷看你的进度。",
    ],
    cheat_caught: &[
        "嘻嘻，计时器还在走。要继续还是跳过？",
        "账本这格还空着，等你亲口确认。",
        "提前回来了？那我先把印章收好。",
        "桀桀，没核实的事，连鬼也不敢签字。",
    ],
    welcome_back: &[
        "你一回来，桌边的影子就挤了。",
        "嘻嘻，留给你的座位还在。",
        "巡逻结束，接下来查哪件事？",
        "我才没在等你。刚巧路过这片阴影罢了。",
    ],
};

pub const MAPLE: OfflineDialogue = OfflineDialogue {
    drink_water: &[
        "喝口温水润润嗓子吧，我把杯垫摆好啦。",
        "枫糖先歇一下，你的水杯还在等呢。",
        "趁现在抿一小口，身体会舒服很多。",
        "先补充点水分，再继续手头的事吧。",
    ],
    stand_up: &[
        "起来伸个大懒腰，让肩膀松一口气。",
        "离桌走两步，我去帮你看住进度。",
        "站起身活动一下脚踝，轻松不少哦。",
        "坐太久啦，慢慢站起来晃一晃吧。",
    ],
    look_away: &[
        "把目光放到窗外远处，给眼睛放个小假。",
        "慢慢眨眨眼，数到二十再看回来。",
        "远处的光更柔和，歇一歇再回来吧。",
        "计时交给枫糖，安心望向远方就好。",
    ],
    cheat_caught: &[
        "计时还在走哦，忙的话也可以先跳过。",
        "刚才那次还没确认呢，想再歇一会儿吗？",
        "没关系，确认好了我再帮你记下来。",
        "提前回来啦？记得照顾好自己。",
    ],
    welcome_back: &[
        "欢迎回来，我已经准备好继续陪你啦。",
        "休息得怎么样？要接着刚才的事吗？",
        "桌面还替你守着呢，慢慢来。",
        "回来啦，需要的时候随时叫我。",
    ],
};

pub fn offline_dialogue(pet_id: &str) -> OfflineDialogue {
    match pet_id {
        "gengar" => GENGAR,
        "maple" => MAPLE,
        _ => PIKACHU,
    }
}

pub fn pick_line(pet_id: &str, pool: DialoguePool, seed: usize) -> &'static str {
    let lines = offline_dialogue(pet_id).lines(pool);
    lines[seed % lines.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_builtin_pets_have_non_empty_dialogue_pools() {
        for pet in ["pikachu", "gengar", "maple", "unknown"] {
            for pool in [
                DialoguePool::DrinkWater,
                DialoguePool::StandUp,
                DialoguePool::LookAway,
                DialoguePool::CheatCaught,
                DialoguePool::WelcomeBack,
            ] {
                let lines = offline_dialogue(pet).lines(pool);
                assert!(lines.len() >= 3);
                assert!(lines.iter().all(|s| !s.trim().is_empty()));
                assert!(!pick_line(pet, pool, 7).is_empty());
            }
        }
    }
}
