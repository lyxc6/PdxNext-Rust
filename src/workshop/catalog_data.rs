//! Static Steam-verified Workshop filter data.

/// One verified game catalog with Steam's raw tag values and display labels.
#[derive(Clone, Copy, Debug)]
pub struct CatalogGame {
    pub app_id: u32,
    pub title: &'static str,
    pub time_windows: &'static [i32],
    pub groups: &'static [CatalogGroup],
}

#[derive(Clone, Copy, Debug)]
pub struct CatalogGroup {
    pub title_en: &'static str,
    pub title_zh: &'static str,
    pub options: &'static [CatalogOption],
}

#[derive(Clone, Copy, Debug)]
pub struct CatalogOption {
    pub value: &'static str,
    pub label_en: &'static str,
    pub label_zh: &'static str,
}

/// Steam only offers a trend window on trending/top-rated results.
pub const COMMON_TIME_WINDOWS: &[i32] = &[7, 30, 90];

const G1158310: &[CatalogGroup] = &[
    CatalogGroup {
        title_en: "Category",
        title_zh: "类别",
        options: &[
            CatalogOption {
                value: "Alternative History",
                label_en: "Alternative History",
                label_zh: "架空历史",
            },
            CatalogOption {
                value: "Balance",
                label_en: "Balance",
                label_zh: "平衡性",
            },
            CatalogOption {
                value: "Character Focuses",
                label_en: "Character Focuses",
                label_zh: "Character Focuses",
            },
            CatalogOption {
                value: "Character Interactions",
                label_en: "Character Interactions",
                label_zh: "Character Interactions",
            },
            CatalogOption {
                value: "Culture",
                label_en: "Culture",
                label_zh: "Culture",
            },
            CatalogOption {
                value: "Decisions",
                label_en: "Decisions",
                label_zh: "决议",
            },
            CatalogOption {
                value: "Events",
                label_en: "Events",
                label_zh: "事件",
            },
            CatalogOption {
                value: "Fixes",
                label_en: "Fixes",
                label_zh: "修复",
            },
            CatalogOption {
                value: "Gameplay",
                label_en: "Gameplay",
                label_zh: "游戏玩法",
            },
            CatalogOption {
                value: "Graphics",
                label_en: "Graphics",
                label_zh: "图形",
            },
            CatalogOption {
                value: "Historical",
                label_en: "Historical",
                label_zh: "历史",
            },
            CatalogOption {
                value: "Map",
                label_en: "Map",
                label_zh: "地图",
            },
            CatalogOption {
                value: "Religion",
                label_en: "Religion",
                label_zh: "宗教",
            },
            CatalogOption {
                value: "Sound",
                label_en: "Sound",
                label_zh: "音效",
            },
            CatalogOption {
                value: "Total Conversion",
                label_en: "Total Conversion",
                label_zh: "完全转换",
            },
            CatalogOption {
                value: "Translation",
                label_en: "Translation",
                label_zh: "翻译",
            },
            CatalogOption {
                value: "Utilities",
                label_en: "Utilities",
                label_zh: "实用工具",
            },
            CatalogOption {
                value: "Warfare",
                label_en: "Warfare",
                label_zh: "战争",
            },
            CatalogOption {
                value: "Interface",
                label_en: "Interface",
                label_zh: "界面",
            },
            CatalogOption {
                value: "Submod",
                label_en: "Submod",
                label_zh: "Submod",
            },
        ],
    },
    CatalogGroup {
        title_en: "Compatible Version",
        title_zh: "兼容版本",
        options: &[
            CatalogOption {
                value: "1.18 'Crane'",
                label_en: "1.18 'Crane'",
                label_zh: "1.18 'Crane'",
            },
            CatalogOption {
                value: "1.17 'Ascendant'",
                label_en: "1.17 'Ascendant'",
                label_zh: "1.17 'Ascendant'",
            },
            CatalogOption {
                value: "1.16 'Chamfron'",
                label_en: "1.16 'Chamfron'",
                label_zh: "1.16 'Chamfron'",
            },
            CatalogOption {
                value: "Older",
                label_en: "Older",
                label_zh: "Older",
            },
            CatalogOption {
                value: "1.19 'Scribe'",
                label_en: "1.19 'Scribe'",
                label_zh: "1.19 'Scribe'",
            },
            CatalogOption {
                value: "1.20 'Crozier'",
                label_en: "1.20 'Crozier'",
                label_zh: "1.20 'Crozier'",
            },
            CatalogOption {
                value: "1.21 'Florin'",
                label_en: "1.21 'Florin'",
                label_zh: "1.21 'Florin'",
            },
        ],
    },
];

const G529340: &[CatalogGroup] = &[
    CatalogGroup {
        title_en: "Category",
        title_zh: "类别",
        options: &[
            CatalogOption {
                value: "Alternative History",
                label_en: "Alternative History",
                label_zh: "架空历史",
            },
            CatalogOption {
                value: "Balance",
                label_en: "Balance",
                label_zh: "平衡性",
            },
            CatalogOption {
                value: "Cultures and Religions",
                label_en: "Cultures and Religions",
                label_zh: "文化与宗教",
            },
            CatalogOption {
                value: "Diplomacy",
                label_en: "Diplomacy",
                label_zh: "外交",
            },
            CatalogOption {
                value: "Events",
                label_en: "Events",
                label_zh: "事件",
            },
            CatalogOption {
                value: "Expansion",
                label_en: "Expansion",
                label_zh: "扩展内容",
            },
            CatalogOption {
                value: "Economy and Buildings",
                label_en: "Economy and Buildings",
                label_zh: "经济与建筑",
            },
            CatalogOption {
                value: "Fixes",
                label_en: "Fixes",
                label_zh: "修复",
            },
            CatalogOption {
                value: "Flags",
                label_en: "Flags",
                label_zh: "旗帜",
            },
            CatalogOption {
                value: "Gameplay",
                label_en: "Gameplay",
                label_zh: "游戏玩法",
            },
            CatalogOption {
                value: "Graphics",
                label_en: "Graphics",
                label_zh: "图形",
            },
            CatalogOption {
                value: "Historical",
                label_en: "Historical",
                label_zh: "历史",
            },
            CatalogOption {
                value: "Interest Groups",
                label_en: "Interest Groups",
                label_zh: "利益集团",
            },
            CatalogOption {
                value: "Journal Entries",
                label_en: "Journal Entries",
                label_zh: "日志条目",
            },
            CatalogOption {
                value: "Map",
                label_en: "Map",
                label_zh: "地图",
            },
            CatalogOption {
                value: "New Nations",
                label_en: "New Nations",
                label_zh: "新国家",
            },
            CatalogOption {
                value: "Pops",
                label_en: "Pops",
                label_zh: "人口",
            },
            CatalogOption {
                value: "Sound",
                label_en: "Sound",
                label_zh: "音效",
            },
            CatalogOption {
                value: "Technologies",
                label_en: "Technologies",
                label_zh: "科技",
            },
            CatalogOption {
                value: "Total Conversion",
                label_en: "Total Conversion",
                label_zh: "完全转换",
            },
            CatalogOption {
                value: "Trade",
                label_en: "Trade",
                label_zh: "贸易",
            },
            CatalogOption {
                value: "Translation",
                label_en: "Translation",
                label_zh: "翻译",
            },
            CatalogOption {
                value: "Utilities",
                label_en: "Utilities",
                label_zh: "实用工具",
            },
            CatalogOption {
                value: "Warfare",
                label_en: "Warfare",
                label_zh: "战争",
            },
        ],
    },
    CatalogGroup {
        title_en: "Update Compatibility",
        title_zh: "更新兼容性",
        options: &[
            CatalogOption {
                value: "Deprecated",
                label_en: "Deprecated",
                label_zh: "已弃用",
            },
            CatalogOption {
                value: "1.9",
                label_en: "1.9",
                label_zh: "1.9",
            },
            CatalogOption {
                value: "1.10",
                label_en: "1.10",
                label_zh: "1.10",
            },
            CatalogOption {
                value: "1.11",
                label_en: "1.11",
                label_zh: "1.11",
            },
            CatalogOption {
                value: "1.12",
                label_en: "1.12",
                label_zh: "1.12",
            },
            CatalogOption {
                value: "1.13",
                label_en: "1.13",
                label_zh: "1.13",
            },
            CatalogOption {
                value: "1.15",
                label_en: "1.15",
                label_zh: "1.15",
            },
        ],
    },
];

const G281990: &[CatalogGroup] = &[CatalogGroup {
    title_en: "Category",
    title_zh: "类别",
    options: &[
        CatalogOption {
            value: "Balance",
            label_en: "Balance",
            label_zh: "平衡性",
        },
        CatalogOption {
            value: "Buildings",
            label_en: "Buildings",
            label_zh: "建筑",
        },
        CatalogOption {
            value: "Diplomacy",
            label_en: "Diplomacy",
            label_zh: "外交",
        },
        CatalogOption {
            value: "Economy",
            label_en: "Economy",
            label_zh: "经济",
        },
        CatalogOption {
            value: "Events",
            label_en: "Events",
            label_zh: "事件",
        },
        CatalogOption {
            value: "Fixes",
            label_en: "Fixes",
            label_zh: "修复",
        },
        CatalogOption {
            value: "Font",
            label_en: "Font",
            label_zh: "字体",
        },
        CatalogOption {
            value: "Galaxy Generation",
            label_en: "Galaxy Generation",
            label_zh: "星系生成",
        },
        CatalogOption {
            value: "Gameplay",
            label_en: "Gameplay",
            label_zh: "游戏玩法",
        },
        CatalogOption {
            value: "Graphics",
            label_en: "Graphics",
            label_zh: "图形",
        },
        CatalogOption {
            value: "Leaders",
            label_en: "Leaders",
            label_zh: "领袖",
        },
        CatalogOption {
            value: "Loading Screen",
            label_en: "Loading Screen",
            label_zh: "加载画面",
        },
        CatalogOption {
            value: "Military",
            label_en: "Military",
            label_zh: "军事",
        },
        CatalogOption {
            value: "Overhaul",
            label_en: "Overhaul",
            label_zh: "全面改造",
        },
        CatalogOption {
            value: "Sound",
            label_en: "Sound",
            label_zh: "音效",
        },
        CatalogOption {
            value: "Spaceships",
            label_en: "Spaceships",
            label_zh: "舰船",
        },
        CatalogOption {
            value: "Species",
            label_en: "Species",
            label_zh: "物种",
        },
        CatalogOption {
            value: "Technologies",
            label_en: "Technologies",
            label_zh: "科技",
        },
        CatalogOption {
            value: "Total Conversion",
            label_en: "Total Conversion",
            label_zh: "完全转换",
        },
        CatalogOption {
            value: "Translation",
            label_en: "Translation",
            label_zh: "翻译",
        },
        CatalogOption {
            value: "Utilities",
            label_en: "Utilities",
            label_zh: "实用工具",
        },
        CatalogOption {
            value: "3.0.8",
            label_en: "3.0.8",
            label_zh: "3.0.8",
        },
        CatalogOption {
            value: "3.0.9",
            label_en: "3.0.9",
            label_zh: "3.0.9",
        },
        CatalogOption {
            value: "3.0.10",
            label_en: "3.0.10",
            label_zh: "3.0.10",
        },
        CatalogOption {
            value: "3.0.11",
            label_en: "3.0.11",
            label_zh: "3.0.11",
        },
    ],
}];

const G236850: &[CatalogGroup] = &[CatalogGroup {
    title_en: "Category",
    title_zh: "类别",
    options: &[
        CatalogOption {
            value: "Alternative History",
            label_en: "Alternative History",
            label_zh: "架空历史",
        },
        CatalogOption {
            value: "Balance",
            label_en: "Balance",
            label_zh: "平衡性",
        },
        CatalogOption {
            value: "events",
            label_en: "events",
            label_zh: "事件",
        },
        CatalogOption {
            value: "Expansion",
            label_en: "Expansion",
            label_zh: "扩展内容",
        },
        CatalogOption {
            value: "Fixes",
            label_en: "Fixes",
            label_zh: "修复",
        },
        CatalogOption {
            value: "Gameplay",
            label_en: "Gameplay",
            label_zh: "游戏玩法",
        },
        CatalogOption {
            value: "graphics",
            label_en: "graphics",
            label_zh: "图形",
        },
        CatalogOption {
            value: "Guide",
            label_en: "Guide",
            label_zh: "指南",
        },
        CatalogOption {
            value: "Historical",
            label_en: "Historical",
            label_zh: "历史",
        },
        CatalogOption {
            value: "Loading Screen",
            label_en: "Loading Screen",
            label_zh: "加载画面",
        },
        CatalogOption {
            value: "Map",
            label_en: "Map",
            label_zh: "地图",
        },
        CatalogOption {
            value: "Military",
            label_en: "Military",
            label_zh: "军事",
        },
        CatalogOption {
            value: "Missions and Decisions",
            label_en: "Missions and Decisions",
            label_zh: "任务与决议",
        },
        CatalogOption {
            value: "National Ideas",
            label_en: "National Ideas",
            label_zh: "国家理念",
        },
        CatalogOption {
            value: "New Nations",
            label_en: "New Nations",
            label_zh: "新国家",
        },
        CatalogOption {
            value: "Religion",
            label_en: "Religion",
            label_zh: "宗教",
        },
        CatalogOption {
            value: "Sound",
            label_en: "Sound",
            label_zh: "音效",
        },
        CatalogOption {
            value: "Technologies",
            label_en: "Technologies",
            label_zh: "科技",
        },
        CatalogOption {
            value: "trade",
            label_en: "trade",
            label_zh: "贸易",
        },
        CatalogOption {
            value: "Translation",
            label_en: "Translation",
            label_zh: "翻译",
        },
        CatalogOption {
            value: "Utilities",
            label_en: "Utilities",
            label_zh: "实用工具",
        },
        CatalogOption {
            value: "Converted from CKII",
            label_en: "Converted from CKII",
            label_zh: "从 CKII 转换",
        },
    ],
}];

const G3450310: &[CatalogGroup] = &[CatalogGroup {
    title_en: "Category",
    title_zh: "类别",
    options: &[
        CatalogOption {
            value: "Alternative History",
            label_en: "Alternative History",
            label_zh: "架空历史",
        },
        CatalogOption {
            value: "Balance",
            label_en: "Balance",
            label_zh: "平衡性",
        },
        CatalogOption {
            value: "Events",
            label_en: "Events",
            label_zh: "事件",
        },
        CatalogOption {
            value: "Fixes",
            label_en: "Fixes",
            label_zh: "修复",
        },
        CatalogOption {
            value: "Gameplay",
            label_en: "Gameplay",
            label_zh: "游戏玩法",
        },
        CatalogOption {
            value: "Historical",
            label_en: "Historical",
            label_zh: "历史",
        },
        CatalogOption {
            value: "Loading Screen",
            label_en: "Loading Screen",
            label_zh: "加载画面",
        },
        CatalogOption {
            value: "Map",
            label_en: "Map",
            label_zh: "地图",
        },
        CatalogOption {
            value: "Military",
            label_en: "Military",
            label_zh: "军事",
        },
        CatalogOption {
            value: "Situations",
            label_en: "Situations",
            label_zh: "Situations",
        },
        CatalogOption {
            value: "Religion",
            label_en: "Religion",
            label_zh: "宗教",
        },
        CatalogOption {
            value: "Sound",
            label_en: "Sound",
            label_zh: "音效",
        },
        CatalogOption {
            value: "Utilities",
            label_en: "Utilities",
            label_zh: "实用工具",
        },
        CatalogOption {
            value: "Translation",
            label_en: "Translation",
            label_zh: "翻译",
        },
        CatalogOption {
            value: "Culture & Art",
            label_en: "Culture & Art",
            label_zh: "Culture & Art",
        },
        CatalogOption {
            value: "Diplomacy",
            label_en: "Diplomacy",
            label_zh: "外交",
        },
        CatalogOption {
            value: "Government and Estates",
            label_en: "Government and Estates",
            label_zh: "Government and Estates",
        },
        CatalogOption {
            value: "Characters",
            label_en: "Characters",
            label_zh: "角色",
        },
        CatalogOption {
            value: "International Organizations",
            label_en: "International Organizations",
            label_zh: "International Organizations",
        },
        CatalogOption {
            value: "User Interface",
            label_en: "User Interface",
            label_zh: "User Interface",
        },
        CatalogOption {
            value: "Flags",
            label_en: "Flags",
            label_zh: "旗帜",
        },
        CatalogOption {
            value: "Textures",
            label_en: "Textures",
            label_zh: "Textures",
        },
        CatalogOption {
            value: "Advancements",
            label_en: "Advancements",
            label_zh: "Advancements",
        },
        CatalogOption {
            value: "Missions",
            label_en: "Missions",
            label_zh: "任务",
        },
        CatalogOption {
            value: "Overhaul",
            label_en: "Overhaul",
            label_zh: "全面改造",
        },
        CatalogOption {
            value: "Trade and Economics",
            label_en: "Trade and Economics",
            label_zh: "Trade and Economics",
        },
    ],
}];

const G394360: &[CatalogGroup] = &[CatalogGroup {
    title_en: "Category",
    title_zh: "类别",
    options: &[
        CatalogOption {
            value: "Alternative History",
            label_en: "Alternative History",
            label_zh: "架空历史",
        },
        CatalogOption {
            value: "Balance",
            label_en: "Balance",
            label_zh: "平衡性",
        },
        CatalogOption {
            value: "Events",
            label_en: "Events",
            label_zh: "事件",
        },
        CatalogOption {
            value: "Fixes",
            label_en: "Fixes",
            label_zh: "修复",
        },
        CatalogOption {
            value: "Gameplay",
            label_en: "Gameplay",
            label_zh: "游戏玩法",
        },
        CatalogOption {
            value: "Graphics",
            label_en: "Graphics",
            label_zh: "图形",
        },
        CatalogOption {
            value: "Historical",
            label_en: "Historical",
            label_zh: "历史",
        },
        CatalogOption {
            value: "Ideologies",
            label_en: "Ideologies",
            label_zh: "Ideologies",
        },
        CatalogOption {
            value: "Map",
            label_en: "Map",
            label_zh: "地图",
        },
        CatalogOption {
            value: "Military",
            label_en: "Military",
            label_zh: "军事",
        },
        CatalogOption {
            value: "National Focuses",
            label_en: "National Focuses",
            label_zh: "National Focuses",
        },
        CatalogOption {
            value: "Sound",
            label_en: "Sound",
            label_zh: "音效",
        },
        CatalogOption {
            value: "Technologies",
            label_en: "Technologies",
            label_zh: "科技",
        },
        CatalogOption {
            value: "Translation",
            label_en: "Translation",
            label_zh: "翻译",
        },
        CatalogOption {
            value: "Utilities",
            label_en: "Utilities",
            label_zh: "实用工具",
        },
    ],
}];

const G859580: &[CatalogGroup] = &[CatalogGroup {
    title_en: "Category",
    title_zh: "类别",
    options: &[
        CatalogOption {
            value: "Characters",
            label_en: "Characters",
            label_zh: "角色",
        },
        CatalogOption {
            value: "Flags",
            label_en: "Flags",
            label_zh: "旗帜",
        },
        CatalogOption {
            value: "Historical",
            label_en: "Historical",
            label_zh: "历史",
        },
        CatalogOption {
            value: "Interface",
            label_en: "Interface",
            label_zh: "界面",
        },
        CatalogOption {
            value: "Ironman Compatible",
            label_en: "Ironman Compatible",
            label_zh: "铁人模式兼容",
        },
        CatalogOption {
            value: "Overhaul",
            label_en: "Overhaul",
            label_zh: "全面改造",
        },
        CatalogOption {
            value: "Portraits",
            label_en: "Portraits",
            label_zh: "肖像",
        },
        CatalogOption {
            value: "Silly",
            label_en: "Silly",
            label_zh: "趣味",
        },
        CatalogOption {
            value: "Total Conversions",
            label_en: "Total Conversions",
            label_zh: "完全转换",
        },
        CatalogOption {
            value: "Unit Graphics",
            label_en: "Unit Graphics",
            label_zh: "单位图形",
        },
        CatalogOption {
            value: "Unit Types",
            label_en: "Unit Types",
            label_zh: "单位类型",
        },
    ],
}];

const G255710: &[CatalogGroup] = &[
    CatalogGroup {
        title_en: "Category",
        title_zh: "类别",
        options: &[
            CatalogOption {
                value: "Map",
                label_en: "Map",
                label_zh: "地图",
            },
            CatalogOption {
                value: "Mod",
                label_en: "Mod",
                label_zh: "Mod",
            },
            CatalogOption {
                value: "SaveGame",
                label_en: "SaveGame",
                label_zh: "SaveGame",
            },
            CatalogOption {
                value: "District Style",
                label_en: "District Style",
                label_zh: "District Style",
            },
            CatalogOption {
                value: "Map Theme",
                label_en: "Map Theme",
                label_zh: "地图主题",
            },
            CatalogOption {
                value: "Scenario",
                label_en: "Scenario",
                label_zh: "场景",
            },
        ],
    },
    CatalogGroup {
        title_en: "Assets",
        title_zh: "资产",
        options: &[
            CatalogOption {
                value: "Building",
                label_en: "Building",
                label_zh: "建筑",
            },
            CatalogOption {
                value: "Prop",
                label_en: "Prop",
                label_zh: "道具",
            },
            CatalogOption {
                value: "Tree",
                label_en: "Tree",
                label_zh: "树木",
            },
            CatalogOption {
                value: "Vehicle",
                label_en: "Vehicle",
                label_zh: "载具",
            },
            CatalogOption {
                value: "Intersection",
                label_en: "Intersection",
                label_zh: "交叉口",
            },
            CatalogOption {
                value: "Park",
                label_en: "Park",
                label_zh: "公园",
            },
            CatalogOption {
                value: "Electricity",
                label_en: "Electricity",
                label_zh: "电力",
            },
            CatalogOption {
                value: "Water & Sewage",
                label_en: "Water & Sewage",
                label_zh: "供水与污水",
            },
            CatalogOption {
                value: "Garbage",
                label_en: "Garbage",
                label_zh: "垃圾",
            },
            CatalogOption {
                value: "Healthcare",
                label_en: "Healthcare",
                label_zh: "医疗",
            },
            CatalogOption {
                value: "Deathcare",
                label_en: "Deathcare",
                label_zh: "殡葬",
            },
            CatalogOption {
                value: "Fire Department",
                label_en: "Fire Department",
                label_zh: "消防",
            },
            CatalogOption {
                value: "Police Department",
                label_en: "Police Department",
                label_zh: "警察",
            },
            CatalogOption {
                value: "Education",
                label_en: "Education",
                label_zh: "教育",
            },
            CatalogOption {
                value: "Transport",
                label_en: "Transport",
                label_zh: "交通",
            },
            CatalogOption {
                value: "Transport Bus",
                label_en: "Transport Bus",
                label_zh: "公交",
            },
            CatalogOption {
                value: "Transport Metro",
                label_en: "Transport Metro",
                label_zh: "地铁",
            },
            CatalogOption {
                value: "Transport Train",
                label_en: "Transport Train",
                label_zh: "火车",
            },
            CatalogOption {
                value: "Transport Ship",
                label_en: "Transport Ship",
                label_zh: "轮船",
            },
            CatalogOption {
                value: "Transport Plane",
                label_en: "Transport Plane",
                label_zh: "飞机",
            },
            CatalogOption {
                value: "Unique Building",
                label_en: "Unique Building",
                label_zh: "独特建筑",
            },
            CatalogOption {
                value: "Monument",
                label_en: "Monument",
                label_zh: "纪念碑",
            },
            CatalogOption {
                value: "Residential",
                label_en: "Residential",
                label_zh: "住宅",
            },
            CatalogOption {
                value: "Residential Low",
                label_en: "Residential Low",
                label_zh: "低密度住宅",
            },
            CatalogOption {
                value: "Residential High",
                label_en: "Residential High",
                label_zh: "高密度住宅",
            },
            CatalogOption {
                value: "Residential Low Eco",
                label_en: "Residential Low Eco",
                label_zh: "生态低密度住宅",
            },
            CatalogOption {
                value: "Residential High Eco",
                label_en: "Residential High Eco",
                label_zh: "生态高密度住宅",
            },
            CatalogOption {
                value: "Residential Wall-to-wall",
                label_en: "Residential Wall-to-wall",
                label_zh: "联排住宅",
            },
            CatalogOption {
                value: "Commercial",
                label_en: "Commercial",
                label_zh: "商业",
            },
            CatalogOption {
                value: "Commercial Low",
                label_en: "Commercial Low",
                label_zh: "低密度商业",
            },
            CatalogOption {
                value: "Commercial High",
                label_en: "Commercial High",
                label_zh: "高密度商业",
            },
            CatalogOption {
                value: "Commercial Tourism",
                label_en: "Commercial Tourism",
                label_zh: "旅游商业",
            },
            CatalogOption {
                value: "Commercial Leisure",
                label_en: "Commercial Leisure",
                label_zh: "休闲商业",
            },
            CatalogOption {
                value: "Commercial Eco",
                label_en: "Commercial Eco",
                label_zh: "生态商业",
            },
            CatalogOption {
                value: "Commercial Wall-to-wall",
                label_en: "Commercial Wall-to-wall",
                label_zh: "联排商业",
            },
            CatalogOption {
                value: "Industrial",
                label_en: "Industrial",
                label_zh: "工业",
            },
            CatalogOption {
                value: "Industrial Generic",
                label_en: "Industrial Generic",
                label_zh: "普通工业",
            },
            CatalogOption {
                value: "Industrial Farming",
                label_en: "Industrial Farming",
                label_zh: "农业工业",
            },
            CatalogOption {
                value: "Industrial Ore",
                label_en: "Industrial Ore",
                label_zh: "矿业工业",
            },
            CatalogOption {
                value: "Industrial Oil",
                label_en: "Industrial Oil",
                label_zh: "石油工业",
            },
            CatalogOption {
                value: "Industrial Forestry",
                label_en: "Industrial Forestry",
                label_zh: "林业工业",
            },
            CatalogOption {
                value: "Office",
                label_en: "Office",
                label_zh: "办公",
            },
            CatalogOption {
                value: "Office Wall-to-wall",
                label_en: "Office Wall-to-wall",
                label_zh: "联排办公",
            },
            CatalogOption {
                value: "Office High Tech",
                label_en: "Office High Tech",
                label_zh: "高科技办公",
            },
            CatalogOption {
                value: "Office Financial",
                label_en: "Office Financial",
                label_zh: "金融办公",
            },
            CatalogOption {
                value: "Transport Taxi",
                label_en: "Transport Taxi",
                label_zh: "出租车",
            },
            CatalogOption {
                value: "Transport Tram",
                label_en: "Transport Tram",
                label_zh: "有轨电车",
            },
            CatalogOption {
                value: "Transport Monorail",
                label_en: "Transport Monorail",
                label_zh: "单轨",
            },
            CatalogOption {
                value: "Transport Cable Car",
                label_en: "Transport Cable Car",
                label_zh: "缆车",
            },
            CatalogOption {
                value: "Citizen",
                label_en: "Citizen",
                label_zh: "市民",
            },
            CatalogOption {
                value: "Road",
                label_en: "Road",
                label_zh: "道路",
            },
            CatalogOption {
                value: "Park Area",
                label_en: "Park Area",
                label_zh: "公园区域",
            },
            CatalogOption {
                value: "Industry Area",
                label_en: "Industry Area",
                label_zh: "工业区域",
            },
            CatalogOption {
                value: "Industry Area Farming",
                label_en: "Industry Area Farming",
                label_zh: "农业区",
            },
            CatalogOption {
                value: "Industry Area Forestry",
                label_en: "Industry Area Forestry",
                label_zh: "林业区",
            },
            CatalogOption {
                value: "Industry Area Oil",
                label_en: "Industry Area Oil",
                label_zh: "石油区",
            },
            CatalogOption {
                value: "Industry Area Ore",
                label_en: "Industry Area Ore",
                label_zh: "矿业区",
            },
            CatalogOption {
                value: "Unique Factory",
                label_en: "Unique Factory",
                label_zh: "独特工厂",
            },
            CatalogOption {
                value: "Campus",
                label_en: "Campus",
                label_zh: "校园",
            },
            CatalogOption {
                value: "Campus Area",
                label_en: "Campus Area",
                label_zh: "校园区域",
            },
            CatalogOption {
                value: "Campus Trade School",
                label_en: "Campus Trade School",
                label_zh: "商学院",
            },
            CatalogOption {
                value: "Campus Liberal Arts College",
                label_en: "Campus Liberal Arts College",
                label_zh: "文理学院",
            },
            CatalogOption {
                value: "Campus University",
                label_en: "Campus University",
                label_zh: "大学",
            },
            CatalogOption {
                value: "Varsity Sports",
                label_en: "Varsity Sports",
                label_zh: "校队体育",
            },
            CatalogOption {
                value: "Fishing Industry",
                label_en: "Fishing Industry",
                label_zh: "渔业",
            },
            CatalogOption {
                value: "Transport Trolleybus",
                label_en: "Transport Trolleybus",
                label_zh: "无轨电车",
            },
            CatalogOption {
                value: "Service Point",
                label_en: "Service Point",
                label_zh: "服务点",
            },
            CatalogOption {
                value: "Hotel",
                label_en: "Hotel",
                label_zh: "酒店",
            },
            CatalogOption {
                value: "Advertiser",
                label_en: "Advertiser",
                label_zh: "广告",
            },
            CatalogOption {
                value: "Parade Group",
                label_en: "Parade Group",
                label_zh: "游行队伍",
            },
            CatalogOption {
                value: "Parade Float",
                label_en: "Parade Float",
                label_zh: "游行花车",
            },
            CatalogOption {
                value: "Parade Performer",
                label_en: "Parade Performer",
                label_zh: "游行表演者",
            },
            CatalogOption {
                value: "Race Car",
                label_en: "Race Car",
                label_zh: "赛车",
            },
            CatalogOption {
                value: "Race Event",
                label_en: "Race Event",
                label_zh: "赛事",
            },
            CatalogOption {
                value: "Race Team",
                label_en: "Race Team",
                label_zh: "赛车队",
            },
        ],
    },
    CatalogGroup {
        title_en: "Misc",
        title_zh: "其他",
        options: &[
            CatalogOption {
                value: "Color Correction LUT",
                label_en: "Color Correction LUT",
                label_zh: "色彩校正 LUT",
            },
            CatalogOption {
                value: "Cinematic Cameras",
                label_en: "Cinematic Cameras",
                label_zh: "电影镜头",
            },
        ],
    },
];

const G203770: &[CatalogGroup] = &[];

const G233450: &[CatalogGroup] = &[CatalogGroup {
    title_en: "Category",
    title_zh: "类别",
    options: &[
        CatalogOption {
            value: "prison",
            label_en: "prison",
            label_zh: "监狱",
        },
        CatalogOption {
            value: "mod",
            label_en: "mod",
            label_zh: "模组",
        },
        CatalogOption {
            value: "translation",
            label_en: "translation",
            label_zh: "翻译",
        },
        CatalogOption {
            value: "graphics and sound",
            label_en: "graphics and sound",
            label_zh: "图形与声音",
        },
        CatalogOption {
            value: "content",
            label_en: "content",
            label_zh: "内容",
        },
        CatalogOption {
            value: "scenario",
            label_en: "scenario",
            label_zh: "场景",
        },
    ],
}];

const G1669000: &[CatalogGroup] = &[CatalogGroup {
    title_en: "Category",
    title_zh: "类别",
    options: &[
        CatalogOption {
            value: "Mod",
            label_en: "Mod",
            label_zh: "Mod",
        },
        CatalogOption {
            value: "Strategic Terrain",
            label_en: "Strategic Terrain",
            label_zh: "战略地形",
        },
        CatalogOption {
            value: "Units",
            label_en: "Units",
            label_zh: "单位",
        },
        CatalogOption {
            value: "Visuals",
            label_en: "Visuals",
            label_zh: "视觉",
        },
        CatalogOption {
            value: "Tomes",
            label_en: "Tomes",
            label_zh: "魔典",
        },
        CatalogOption {
            value: "Spells",
            label_en: "Spells",
            label_zh: "法术",
        },
        CatalogOption {
            value: "Unit Enchantments",
            label_en: "Unit Enchantments",
            label_zh: "单位附魔",
        },
        CatalogOption {
            value: "Heroes",
            label_en: "Heroes",
            label_zh: "英雄",
        },
        CatalogOption {
            value: "Cultures",
            label_en: "Cultures",
            label_zh: "文化",
        },
        CatalogOption {
            value: "Forms",
            label_en: "Forms",
            label_zh: "形态",
        },
        CatalogOption {
            value: "Text",
            label_en: "Text",
            label_zh: "文本",
        },
        CatalogOption {
            value: "Balance",
            label_en: "Balance",
            label_zh: "平衡性",
        },
        CatalogOption {
            value: "Convenience",
            label_en: "Convenience",
            label_zh: "便利性",
        },
        CatalogOption {
            value: "Society Traits",
            label_en: "Society Traits",
            label_zh: "社会特质",
        },
        CatalogOption {
            value: "Tactical Terrain",
            label_en: "Tactical Terrain",
            label_zh: "战术地形",
        },
        CatalogOption {
            value: "Interface",
            label_en: "Interface",
            label_zh: "界面",
        },
        CatalogOption {
            value: "Combat Maps",
            label_en: "Combat Maps",
            label_zh: "战斗地图",
        },
        CatalogOption {
            value: "Leaders",
            label_en: "Leaders",
            label_zh: "领袖",
        },
        CatalogOption {
            value: "Form Traits",
            label_en: "Form Traits",
            label_zh: "形态特质",
        },
        CatalogOption {
            value: "Transformations",
            label_en: "Transformations",
            label_zh: "转化",
        },
        CatalogOption {
            value: "Abilities",
            label_en: "Abilities",
            label_zh: "能力",
        },
        CatalogOption {
            value: "City Upgrades",
            label_en: "City Upgrades",
            label_zh: "城市升级",
        },
        CatalogOption {
            value: "Economy",
            label_en: "Economy",
            label_zh: "经济",
        },
        CatalogOption {
            value: "Compatibility",
            label_en: "Compatibility",
            label_zh: "兼容性",
        },
        CatalogOption {
            value: "Items",
            label_en: "Items",
            label_zh: "物品",
        },
        CatalogOption {
            value: "Mechanics Overhaul",
            label_en: "Mechanics Overhaul",
            label_zh: "机制改造",
        },
        CatalogOption {
            value: "Locations",
            label_en: "Locations",
            label_zh: "地点",
        },
        CatalogOption {
            value: "Adventures",
            label_en: "Adventures",
            label_zh: "冒险",
        },
        CatalogOption {
            value: "Realm Traits",
            label_en: "Realm Traits",
            label_zh: "国度特质",
        },
        CatalogOption {
            value: "Realm Templates",
            label_en: "Realm Templates",
            label_zh: "国度模板",
        },
        CatalogOption {
            value: "Animations",
            label_en: "Animations",
            label_zh: "动画",
        },
        CatalogOption {
            value: "Combat Enchantments",
            label_en: "Combat Enchantments",
            label_zh: "战斗附魔",
        },
        CatalogOption {
            value: "Audio",
            label_en: "Audio",
            label_zh: "音频",
        },
        CatalogOption {
            value: "Diplomacy",
            label_en: "Diplomacy",
            label_zh: "外交",
        },
        CatalogOption {
            value: "Siege Projects",
            label_en: "Siege Projects",
            label_zh: "围城工程",
        },
        CatalogOption {
            value: "Particles",
            label_en: "Particles",
            label_zh: "粒子",
        },
        CatalogOption {
            value: "Story Realms",
            label_en: "Story Realms",
            label_zh: "故事国度",
        },
        CatalogOption {
            value: "Story Realm",
            label_en: "Story Realm",
            label_zh: "故事国度",
        },
        CatalogOption {
            value: "Mods",
            label_en: "Mods",
            label_zh: "模组",
        },
        CatalogOption {
            value: "Translation",
            label_en: "Translation",
            label_zh: "翻译",
        },
        CatalogOption {
            value: "Language",
            label_en: "Language",
            label_zh: "语言",
        },
        CatalogOption {
            value: "Gameplay",
            label_en: "Gameplay",
            label_zh: "游戏玩法",
        },
    ],
}];

const G718850: &[CatalogGroup] = &[CatalogGroup {
    title_en: "Category",
    title_zh: "类别",
    options: &[
        CatalogOption {
            value: "Campaign",
            label_en: "Campaign",
            label_zh: "战役",
        },
        CatalogOption {
            value: "Balance Update",
            label_en: "Balance Update",
            label_zh: "平衡更新",
        },
        CatalogOption {
            value: "New Content",
            label_en: "New Content",
            label_zh: "新内容",
        },
        CatalogOption {
            value: "New Visuals",
            label_en: "New Visuals",
            label_zh: "新视觉",
        },
        CatalogOption {
            value: "Visual Update",
            label_en: "Visual Update",
            label_zh: "视觉更新",
        },
        CatalogOption {
            value: "Abilities",
            label_en: "Abilities",
            label_zh: "能力",
        },
        CatalogOption {
            value: "Audio",
            label_en: "Audio",
            label_zh: "音频",
        },
        CatalogOption {
            value: "Buildings",
            label_en: "Buildings",
            label_zh: "建筑",
        },
        CatalogOption {
            value: "Heroes",
            label_en: "Heroes",
            label_zh: "英雄",
        },
        CatalogOption {
            value: "Interface",
            label_en: "Interface",
            label_zh: "界面",
        },
        CatalogOption {
            value: "Items",
            label_en: "Items",
            label_zh: "物品",
        },
        CatalogOption {
            value: "Leaders",
            label_en: "Leaders",
            label_zh: "领袖",
        },
        CatalogOption {
            value: "RMG",
            label_en: "RMG",
            label_zh: "随机地图",
        },
        CatalogOption {
            value: "Terrain",
            label_en: "Terrain",
            label_zh: "地形",
        },
        CatalogOption {
            value: "Units",
            label_en: "Units",
            label_zh: "单位",
        },
        CatalogOption {
            value: "Compatibility",
            label_en: "Compatibility",
            label_zh: "兼容性",
        },
        CatalogOption {
            value: "Used by RMG",
            label_en: "Used by RMG",
            label_zh: "随机地图使用",
        },
        CatalogOption {
            value: "Diplomancy",
            label_en: "Diplomancy",
            label_zh: "外交",
        },
        CatalogOption {
            value: "Scenario",
            label_en: "Scenario",
            label_zh: "场景",
        },
        CatalogOption {
            value: "Mod",
            label_en: "Mod",
            label_zh: "Mod",
        },
        CatalogOption {
            value: "Mechanics Overhaul",
            label_en: "Mechanics Overhaul",
            label_zh: "机制改造",
        },
        CatalogOption {
            value: "Convenience",
            label_en: "Convenience",
            label_zh: "便利性",
        },
        CatalogOption {
            value: "Skills & Operations",
            label_en: "Skills & Operations",
            label_zh: "技能与行动",
        },
        CatalogOption {
            value: "Language",
            label_en: "Language",
            label_zh: "语言",
        },
    ],
}];

const G464920: &[CatalogGroup] = &[CatalogGroup {
    title_en: "Category",
    title_zh: "类别",
    options: &[
        CatalogOption {
            value: "Buildings",
            label_en: "Buildings",
            label_zh: "建筑",
        },
        CatalogOption {
            value: "Cosmetics",
            label_en: "Cosmetics",
            label_zh: "装饰",
        },
        CatalogOption {
            value: "Colony Logos",
            label_en: "Colony Logos",
            label_zh: "殖民地标志",
        },
        CatalogOption {
            value: "Commander Profile",
            label_en: "Commander Profile",
            label_zh: "指挥官档案",
        },
        CatalogOption {
            value: "Crops",
            label_en: "Crops",
            label_zh: "作物",
        },
        CatalogOption {
            value: "Gameplay",
            label_en: "Gameplay",
            label_zh: "游戏玩法",
        },
        CatalogOption {
            value: "Interface",
            label_en: "Interface",
            label_zh: "界面",
        },
        CatalogOption {
            value: "Lightmodels",
            label_en: "Lightmodels",
            label_zh: "光照模型",
        },
        CatalogOption {
            value: "Mission Sponsors",
            label_en: "Mission Sponsors",
            label_zh: "任务赞助",
        },
        CatalogOption {
            value: "Photo Filters",
            label_en: "Photo Filters",
            label_zh: "照片滤镜",
        },
        CatalogOption {
            value: "Translations",
            label_en: "Translations",
            label_zh: "翻译",
        },
        CatalogOption {
            value: "Radio",
            label_en: "Radio",
            label_zh: "广播",
        },
        CatalogOption {
            value: "Research",
            label_en: "Research",
            label_zh: "研究",
        },
        CatalogOption {
            value: "Tools",
            label_en: "Tools",
            label_zh: "工具",
        },
        CatalogOption {
            value: "Traits",
            label_en: "Traits",
            label_zh: "特质",
        },
        CatalogOption {
            value: "Other",
            label_en: "Other",
            label_zh: "其他",
        },
        CatalogOption {
            value: "Terraforming",
            label_en: "Terraforming",
            label_zh: "地球化",
        },
        CatalogOption {
            value: "Landscaping",
            label_en: "Landscaping",
            label_zh: "地形美化",
        },
        CatalogOption {
            value: "Vegetation",
            label_en: "Vegetation",
            label_zh: "植被",
        },
    ],
}];

const G3215050: &[CatalogGroup] = &[CatalogGroup {
    title_en: "Category",
    title_zh: "类别",
    options: &[
        CatalogOption {
            value: "Commander Profile",
            label_en: "Commander Profile",
            label_zh: "指挥官档案",
        },
        CatalogOption {
            value: "Mission Sponsors",
            label_en: "Mission Sponsors",
            label_zh: "任务赞助",
        },
        CatalogOption {
            value: "Colony Logos",
            label_en: "Colony Logos",
            label_zh: "殖民地标志",
        },
        CatalogOption {
            value: "Gameplay",
            label_en: "Gameplay",
            label_zh: "游戏玩法",
        },
        CatalogOption {
            value: "Buildings",
            label_en: "Buildings",
            label_zh: "建筑",
        },
        CatalogOption {
            value: "Research",
            label_en: "Research",
            label_zh: "研究",
        },
        CatalogOption {
            value: "Crops",
            label_en: "Crops",
            label_zh: "作物",
        },
        CatalogOption {
            value: "Traits",
            label_en: "Traits",
            label_zh: "特质",
        },
        CatalogOption {
            value: "Radio",
            label_en: "Radio",
            label_zh: "广播",
        },
        CatalogOption {
            value: "Lightmodels",
            label_en: "Lightmodels",
            label_zh: "光照模型",
        },
        CatalogOption {
            value: "Translations",
            label_en: "Translations",
            label_zh: "翻译",
        },
        CatalogOption {
            value: "Cosmetics",
            label_en: "Cosmetics",
            label_zh: "装饰",
        },
        CatalogOption {
            value: "Interface",
            label_en: "Interface",
            label_zh: "界面",
        },
        CatalogOption {
            value: "Tools",
            label_en: "Tools",
            label_zh: "工具",
        },
        CatalogOption {
            value: "Other",
            label_en: "Other",
            label_zh: "其他",
        },
        CatalogOption {
            value: "Terraforming",
            label_en: "Terraforming",
            label_zh: "地球化",
        },
        CatalogOption {
            value: "Landscaping",
            label_en: "Landscaping",
            label_zh: "地形美化",
        },
        CatalogOption {
            value: "Vegetation",
            label_en: "Vegetation",
            label_zh: "植被",
        },
        CatalogOption {
            value: "Faction",
            label_en: "Faction",
            label_zh: "派系",
        },
        CatalogOption {
            value: "Law",
            label_en: "Law",
            label_zh: "法律",
        },
        CatalogOption {
            value: "Photo Filters",
            label_en: "Photo Filters",
            label_zh: "照片滤镜",
        },
    ],
}];

const G684450: &[CatalogGroup] = &[];

const G983870: &[CatalogGroup] = &[CatalogGroup {
    title_en: "Category",
    title_zh: "类别",
    options: &[
        CatalogOption {
            value: "test",
            label_en: "test",
            label_zh: "测试",
        },
        CatalogOption {
            value: "Tools",
            label_en: "Tools",
            label_zh: "工具",
        },
        CatalogOption {
            value: "Blueprints",
            label_en: "Blueprints",
            label_zh: "蓝图",
        },
        CatalogOption {
            value: "Library",
            label_en: "Library",
            label_zh: "库",
        },
        CatalogOption {
            value: "Decor",
            label_en: "Decor",
            label_zh: "装饰",
        },
        CatalogOption {
            value: "Skin",
            label_en: "Skin",
            label_zh: "皮肤",
        },
        CatalogOption {
            value: "Tweak",
            label_en: "Tweak",
            label_zh: "调整",
        },
        CatalogOption {
            value: "Data System",
            label_en: "Data System",
            label_zh: "数据系统",
        },
        CatalogOption {
            value: " Tools",
            label_en: " Tools",
            label_zh: " Tools",
        },
        CatalogOption {
            value: "Tool",
            label_en: "Tool",
            label_zh: "工具",
        },
        CatalogOption {
            value: "Client Only",
            label_en: "Client Only",
            label_zh: "仅客户端",
        },
        CatalogOption {
            value: "Tweaks",
            label_en: "Tweaks",
            label_zh: "调整",
        },
        CatalogOption {
            value: "Research",
            label_en: "Research",
            label_zh: "研究",
        },
        CatalogOption {
            value: "UI/UX",
            label_en: "UI/UX",
            label_zh: "界面/体验",
        },
        CatalogOption {
            value: "Recipes",
            label_en: "Recipes",
            label_zh: "配方",
        },
        CatalogOption {
            value: "Cheat",
            label_en: "Cheat",
            label_zh: "作弊",
        },
        CatalogOption {
            value: "Bus",
            label_en: "Bus",
            label_zh: "公交",
        },
        CatalogOption {
            value: "Belt",
            label_en: "Belt",
            label_zh: "传送带",
        },
        CatalogOption {
            value: "Conveyor",
            label_en: "Conveyor",
            label_zh: "输送机",
        },
        CatalogOption {
            value: " Client Only",
            label_en: " Client Only",
            label_zh: " Client Only",
        },
        CatalogOption {
            value: " Power",
            label_en: " Power",
            label_zh: " Power",
        },
        CatalogOption {
            value: "Gas",
            label_en: "Gas",
            label_zh: "气体",
        },
        CatalogOption {
            value: "Barrel",
            label_en: "Barrel",
            label_zh: "桶",
        },
        CatalogOption {
            value: "fluid",
            label_en: "fluid",
            label_zh: "流体",
        },
        CatalogOption {
            value: "OP",
            label_en: "OP",
            label_zh: "过强",
        },
        CatalogOption {
            value: "Storage",
            label_en: "Storage",
            label_zh: "存储",
        },
        CatalogOption {
            value: "Chest",
            label_en: "Chest",
            label_zh: "箱子",
        },
        CatalogOption {
            value: "Container",
            label_en: "Container",
            label_zh: "容器",
        },
        CatalogOption {
            value: " Tweak",
            label_en: " Tweak",
            label_zh: " Tweak",
        },
        CatalogOption {
            value: " Recipe",
            label_en: " Recipe",
            label_zh: " Recipe",
        },
        CatalogOption {
            value: " OP",
            label_en: " OP",
            label_zh: " OP",
        },
        CatalogOption {
            value: "Buffer",
            label_en: "Buffer",
            label_zh: "Buffer",
        },
        CatalogOption {
            value: " Storage",
            label_en: " Storage",
            label_zh: " Storage",
        },
        CatalogOption {
            value: "warehouse",
            label_en: "warehouse",
            label_zh: "仓库",
        },
        CatalogOption {
            value: " Configurable",
            label_en: " Configurable",
            label_zh: " Configurable",
        },
        CatalogOption {
            value: "fuel",
            label_en: "fuel",
            label_zh: "燃料",
        },
        CatalogOption {
            value: "waste gas",
            label_en: "waste gas",
            label_zh: "废气",
        },
        CatalogOption {
            value: "greenhouse",
            label_en: "greenhouse",
            label_zh: "温室",
        },
        CatalogOption {
            value: "Elevator",
            label_en: "Elevator",
            label_zh: "电梯",
        },
        CatalogOption {
            value: "Light",
            label_en: "Light",
            label_zh: "灯光",
        },
        CatalogOption {
            value: "Decoration",
            label_en: "Decoration",
            label_zh: "装饰",
        },
        CatalogOption {
            value: "Building",
            label_en: "Building",
            label_zh: "建筑",
        },
        CatalogOption {
            value: " adjust",
            label_en: " adjust",
            label_zh: " adjust",
        },
        CatalogOption {
            value: "Power",
            label_en: "Power",
            label_zh: "电力",
        },
        CatalogOption {
            value: "Casting",
            label_en: "Casting",
            label_zh: "铸造",
        },
        CatalogOption {
            value: " Chained",
            label_en: " Chained",
            label_zh: " Chained",
        },
        CatalogOption {
            value: "First Mod",
            label_en: "First Mod",
            label_zh: "首个模组",
        },
        CatalogOption {
            value: "Oil",
            label_en: "Oil",
            label_zh: "石油",
        },
        CatalogOption {
            value: "Transport",
            label_en: "Transport",
            label_zh: "交通",
        },
        CatalogOption {
            value: "Added Freight elevators",
            label_en: "Added Freight elevators",
            label_zh: "新增货运电梯",
        },
        CatalogOption {
            value: "MAP",
            label_en: "MAP",
            label_zh: "地图",
        },
        CatalogOption {
            value: " zoom",
            label_en: " zoom",
            label_zh: " zoom",
        },
        CatalogOption {
            value: " map",
            label_en: " map",
            label_zh: " map",
        },
        CatalogOption {
            value: "automation",
            label_en: "automation",
            label_zh: "自动化",
        },
        CatalogOption {
            value: "Cheaty",
            label_en: "Cheaty",
            label_zh: "作弊",
        },
        CatalogOption {
            value: "rename",
            label_en: "rename",
            label_zh: "重命名",
        },
        CatalogOption {
            value: " Recipes",
            label_en: " Recipes",
            label_zh: " Recipes",
        },
        CatalogOption {
            value: " Machine",
            label_en: " Machine",
            label_zh: " Machine",
        },
        CatalogOption {
            value: " Unique Machine",
            label_en: " Unique Machine",
            label_zh: " Unique Machine",
        },
        CatalogOption {
            value: " Unique Building",
            label_en: " Unique Building",
            label_zh: " Unique Building",
        },
        CatalogOption {
            value: " Unique",
            label_en: " Unique",
            label_zh: " Unique",
        },
        CatalogOption {
            value: "Recipe",
            label_en: "Recipe",
            label_zh: "配方",
        },
        CatalogOption {
            value: "Space",
            label_en: "Space",
            label_zh: "太空",
        },
        CatalogOption {
            value: "Space Ship",
            label_en: "Space Ship",
            label_zh: "太空船",
        },
        CatalogOption {
            value: "Space Storage",
            label_en: "Space Storage",
            label_zh: "太空存储",
        },
        CatalogOption {
            value: "Galactic Market",
            label_en: "Galactic Market",
            label_zh: "银河市场",
        },
        CatalogOption {
            value: "QOL upgrade",
            label_en: "QOL upgrade",
            label_zh: "体验改进",
        },
        CatalogOption {
            value: "  geothermal upgrade",
            label_en: "  geothermal upgrade",
            label_zh: "  geothermal upgrade",
        },
        CatalogOption {
            value: "Barreling",
            label_en: "Barreling",
            label_zh: "装桶",
        },
        CatalogOption {
            value: " QOL change",
            label_en: " QOL change",
            label_zh: " QOL change",
        },
        CatalogOption {
            value: " Space Storage",
            label_en: " Space Storage",
            label_zh: " Space Storage",
        },
        CatalogOption {
            value: " Galactic Market",
            label_en: " Galactic Market",
            label_zh: " Galactic Market",
        },
        CatalogOption {
            value: "inventory",
            label_en: "inventory",
            label_zh: "库存",
        },
        CatalogOption {
            value: "upgrades",
            label_en: "upgrades",
            label_zh: "升级",
        },
        CatalogOption {
            value: "Immersion",
            label_en: "Immersion",
            label_zh: "沉浸感",
        },
        CatalogOption {
            value: " Challenge",
            label_en: " Challenge",
            label_zh: " Challenge",
        },
        CatalogOption {
            value: " Difficulty",
            label_en: " Difficulty",
            label_zh: " Difficulty",
        },
        CatalogOption {
            value: "QOL",
            label_en: "QOL",
            label_zh: "体验改进",
        },
        CatalogOption {
            value: "Debug",
            label_en: "Debug",
            label_zh: "调试",
        },
        CatalogOption {
            value: " testing",
            label_en: " testing",
            label_zh: " testing",
        },
        CatalogOption {
            value: "telluxite",
            label_en: "telluxite",
            label_zh: "telluxite",
        },
        CatalogOption {
            value: " ore",
            label_en: " ore",
            label_zh: " ore",
        },
        CatalogOption {
            value: " crusher",
            label_en: " crusher",
            label_zh: " crusher",
        },
        CatalogOption {
            value: "olumite distillation",
            label_en: "olumite distillation",
            label_zh: "olumite distillation",
        },
        CatalogOption {
            value: "ore vein miner",
            label_en: "ore vein miner",
            label_zh: "ore vein miner",
        },
        CatalogOption {
            value: "smelter lava firmalite sheet",
            label_en: "smelter lava firmalite sheet",
            label_zh: "smelter lava firmalite sheet",
        },
        CatalogOption {
            value: "vein ore miner",
            label_en: "vein ore miner",
            label_zh: "vein ore miner",
        },
        CatalogOption {
            value: "dynamite",
            label_en: "dynamite",
            label_zh: "炸药",
        },
        CatalogOption {
            value: "explosive",
            label_en: "explosive",
            label_zh: "爆炸物",
        },
        CatalogOption {
            value: "Lights",
            label_en: "Lights",
            label_zh: "灯光",
        },
        CatalogOption {
            value: "Alpha version",
            label_en: "Alpha version",
            label_zh: "Alpha 版本",
        },
        CatalogOption {
            value: " UI/UX",
            label_en: " UI/UX",
            label_zh: " UI/UX",
        },
        CatalogOption {
            value: "Client",
            label_en: "Client",
            label_zh: "客户端",
        },
        CatalogOption {
            value: " UI",
            label_en: " UI",
            label_zh: " UI",
        },
        CatalogOption {
            value: " QoL",
            label_en: " QoL",
            label_zh: " QoL",
        },
        CatalogOption {
            value: "burnable",
            label_en: "burnable",
            label_zh: "可燃",
        },
        CatalogOption {
            value: "Olumite",
            label_en: "Olumite",
            label_zh: "欧鲁矿",
        },
        CatalogOption {
            value: "Recipies",
            label_en: "Recipies",
            label_zh: "配方",
        },
        CatalogOption {
            value: " Gui",
            label_en: " Gui",
            label_zh: " Gui",
        },
        CatalogOption {
            value: " Utility ",
            label_en: " Utility ",
            label_zh: " Utility ",
        },
        CatalogOption {
            value: " Xeno",
            label_en: " Xeno",
            label_zh: " Xeno",
        },
        CatalogOption {
            value: "UI",
            label_en: "UI",
            label_zh: "界面",
        },
        CatalogOption {
            value: "HUD",
            label_en: "HUD",
            label_zh: "平视显示",
        },
        CatalogOption {
            value: " Client",
            label_en: " Client",
            label_zh: " Client",
        },
        CatalogOption {
            value: " ToolBelt",
            label_en: " ToolBelt",
            label_zh: " ToolBelt",
        },
        CatalogOption {
            value: "ToolBelt",
            label_en: "ToolBelt",
            label_zh: "ToolBelt",
        },
        CatalogOption {
            value: "Controls",
            label_en: "Controls",
            label_zh: "控制",
        },
        CatalogOption {
            value: "Trade",
            label_en: "Trade",
            label_zh: "贸易",
        },
        CatalogOption {
            value: "Dashboard",
            label_en: "Dashboard",
            label_zh: "仪表盘",
        },
        CatalogOption {
            value: "Economy",
            label_en: "Economy",
            label_zh: "经济",
        },
        CatalogOption {
            value: "Logistics",
            label_en: "Logistics",
            label_zh: "物流",
        },
        CatalogOption {
            value: "Quality of Life",
            label_en: "Quality of Life",
            label_zh: "体验改进",
        },
    ],
}];

const G1622900: &[CatalogGroup] = &[CatalogGroup {
    title_en: "Category",
    title_zh: "类别",
    options: &[
        CatalogOption {
            value: "Anomalies",
            label_en: "Anomalies",
            label_zh: "异常现象",
        },
        CatalogOption {
            value: "Buildings",
            label_en: "Buildings",
            label_zh: "建筑",
        },
        CatalogOption {
            value: "Diplomacy",
            label_en: "Diplomacy",
            label_zh: "外交",
        },
        CatalogOption {
            value: "Espionage",
            label_en: "Espionage",
            label_zh: "间谍",
        },
        CatalogOption {
            value: "Government",
            label_en: "Government",
            label_zh: "政府",
        },
        CatalogOption {
            value: "Missions",
            label_en: "Missions",
            label_zh: "任务",
        },
        CatalogOption {
            value: "Tech",
            label_en: "Tech",
            label_zh: "科技",
        },
        CatalogOption {
            value: "Colonies",
            label_en: "Colonies",
            label_zh: "殖民地",
        },
        CatalogOption {
            value: "Federation",
            label_en: "Federation",
            label_zh: "联邦",
        },
        CatalogOption {
            value: "Planets",
            label_en: "Planets",
            label_zh: "行星",
        },
        CatalogOption {
            value: "Pops",
            label_en: "Pops",
            label_zh: "人口",
        },
        CatalogOption {
            value: "Scripting",
            label_en: "Scripting",
            label_zh: "脚本",
        },
        CatalogOption {
            value: "Events",
            label_en: "Events",
            label_zh: "事件",
        },
        CatalogOption {
            value: "Warfare",
            label_en: "Warfare",
            label_zh: "战争",
        },
        CatalogOption {
            value: "Ships",
            label_en: "Ships",
            label_zh: "舰船",
        },
        CatalogOption {
            value: "Economy",
            label_en: "Economy",
            label_zh: "经济",
        },
        CatalogOption {
            value: "Factions",
            label_en: "Factions",
            label_zh: "派系",
        },
        CatalogOption {
            value: "Decisions",
            label_en: "Decisions",
            label_zh: "决议",
        },
        CatalogOption {
            value: "UI",
            label_en: "UI",
            label_zh: "界面",
        },
        CatalogOption {
            value: "Graphics",
            label_en: "Graphics",
            label_zh: "图形",
        },
        CatalogOption {
            value: "Utilities",
            label_en: "Utilities",
            label_zh: "实用工具",
        },
        CatalogOption {
            value: "Klingon",
            label_en: "Klingon",
            label_zh: "Klingon",
        },
        CatalogOption {
            value: "FX",
            label_en: "FX",
            label_zh: "特效",
        },
        CatalogOption {
            value: "Romulan",
            label_en: "Romulan",
            label_zh: "Romulan",
        },
        CatalogOption {
            value: "Cardassian",
            label_en: "Cardassian",
            label_zh: "Cardassian",
        },
        CatalogOption {
            value: "Starbases",
            label_en: "Starbases",
            label_zh: "星际基地",
        },
        CatalogOption {
            value: "Travel",
            label_en: "Travel",
            label_zh: "航行",
        },
        CatalogOption {
            value: "Traditions",
            label_en: "Traditions",
            label_zh: "传统",
        },
        CatalogOption {
            value: "Subject",
            label_en: "Subject",
            label_zh: "附庸",
        },
        CatalogOption {
            value: "Traits",
            label_en: "Traits",
            label_zh: "特质",
        },
        CatalogOption {
            value: "Species",
            label_en: "Species",
            label_zh: "物种",
        },
        CatalogOption {
            value: "Music",
            label_en: "Music",
            label_zh: "音乐",
        },
        CatalogOption {
            value: "Ascension",
            label_en: "Ascension",
            label_zh: "飞升",
        },
        CatalogOption {
            value: "Megastructures",
            label_en: "Megastructures",
            label_zh: "巨构",
        },
        CatalogOption {
            value: "Hazards",
            label_en: "Hazards",
            label_zh: "危险",
        },
        CatalogOption {
            value: "Colonises",
            label_en: "Colonises",
            label_zh: "殖民",
        },
        CatalogOption {
            value: "Contenders",
            label_en: "Contenders",
            label_zh: "竞争者",
        },
        CatalogOption {
            value: "Districts",
            label_en: "Districts",
            label_zh: "区划",
        },
        CatalogOption {
            value: "Translation",
            label_en: "Translation",
            label_zh: "翻译",
        },
    ],
}];

const G1268590: &[CatalogGroup] = &[];

const G604540: &[CatalogGroup] = &[CatalogGroup {
    title_en: "Category",
    title_zh: "类别",
    options: &[
        CatalogOption {
            value: "Total Conversion",
            label_en: "Total Conversion",
            label_zh: "完全转换",
        },
        CatalogOption {
            value: "Localization",
            label_en: "Localization",
            label_zh: "本地化",
        },
        CatalogOption {
            value: "Gameplay",
            label_en: "Gameplay",
            label_zh: "游戏玩法",
        },
        CatalogOption {
            value: "Missions",
            label_en: "Missions",
            label_zh: "任务",
        },
        CatalogOption {
            value: "Gameplay Tweaks",
            label_en: "Gameplay Tweaks",
            label_zh: "玩法调整",
        },
        CatalogOption {
            value: "Items",
            label_en: "Items",
            label_zh: "物品",
        },
        CatalogOption {
            value: "Bosses",
            label_en: "Bosses",
            label_zh: "首领",
        },
        CatalogOption {
            value: "Gangsters",
            label_en: "Gangsters",
            label_zh: "黑帮",
        },
        CatalogOption {
            value: "Combat",
            label_en: "Combat",
            label_zh: "战斗",
        },
        CatalogOption {
            value: "Events",
            label_en: "Events",
            label_zh: "事件",
        },
        CatalogOption {
            value: "Abilities",
            label_en: "Abilities",
            label_zh: "能力",
        },
        CatalogOption {
            value: "Rackets",
            label_en: "Rackets",
            label_zh: "产业",
        },
        CatalogOption {
            value: "Overhauls",
            label_en: "Overhauls",
            label_zh: "全面改造",
        },
    ],
}];

const G1380910: &[CatalogGroup] = &[CatalogGroup {
    title_en: "Category",
    title_zh: "类别",
    options: &[
        CatalogOption {
            value: "Ship",
            label_en: "Ship",
            label_zh: "飞船",
        },
        CatalogOption {
            value: "Mod",
            label_en: "Mod",
            label_zh: "Mod",
        },
        CatalogOption {
            value: "v0.14",
            label_en: "v0.14",
            label_zh: "v0.14",
        },
        CatalogOption {
            value: "v0.15",
            label_en: "v0.15",
            label_zh: "v0.15",
        },
        CatalogOption {
            value: "Cheat",
            label_en: "Cheat",
            label_zh: "作弊",
        },
    ],
}];

pub const CATALOG: &[CatalogGame] = &[
    CatalogGame {
        app_id: 1158310,
        title: "Crusader Kings III",
        time_windows: COMMON_TIME_WINDOWS,
        groups: G1158310,
    },
    CatalogGame {
        app_id: 529340,
        title: "Victoria 3",
        time_windows: COMMON_TIME_WINDOWS,
        groups: G529340,
    },
    CatalogGame {
        app_id: 281990,
        title: "Stellaris",
        time_windows: COMMON_TIME_WINDOWS,
        groups: G281990,
    },
    CatalogGame {
        app_id: 236850,
        title: "Europa Universalis IV",
        time_windows: COMMON_TIME_WINDOWS,
        groups: G236850,
    },
    CatalogGame {
        app_id: 3450310,
        title: "Europa Universalis V",
        time_windows: COMMON_TIME_WINDOWS,
        groups: G3450310,
    },
    CatalogGame {
        app_id: 394360,
        title: "Hearts of Iron IV",
        time_windows: COMMON_TIME_WINDOWS,
        groups: G394360,
    },
    CatalogGame {
        app_id: 859580,
        title: "Imperator: Rome",
        time_windows: COMMON_TIME_WINDOWS,
        groups: G859580,
    },
    CatalogGame {
        app_id: 255710,
        title: "Cities: Skylines",
        time_windows: COMMON_TIME_WINDOWS,
        groups: G255710,
    },
    CatalogGame {
        app_id: 203770,
        title: "Crusader Kings II",
        time_windows: COMMON_TIME_WINDOWS,
        groups: G203770,
    },
    CatalogGame {
        app_id: 233450,
        title: "Prison Architect",
        time_windows: COMMON_TIME_WINDOWS,
        groups: G233450,
    },
    CatalogGame {
        app_id: 1669000,
        title: "Age of Wonders 4",
        time_windows: COMMON_TIME_WINDOWS,
        groups: G1669000,
    },
    CatalogGame {
        app_id: 718850,
        title: "Age of Wonders: Planetfall",
        time_windows: COMMON_TIME_WINDOWS,
        groups: G718850,
    },
    CatalogGame {
        app_id: 464920,
        title: "Surviving Mars",
        time_windows: COMMON_TIME_WINDOWS,
        groups: G464920,
    },
    CatalogGame {
        app_id: 3215050,
        title: "Surviving Mars: Relaunched",
        time_windows: COMMON_TIME_WINDOWS,
        groups: G3215050,
    },
    CatalogGame {
        app_id: 684450,
        title: "Surviving the Aftermath",
        time_windows: COMMON_TIME_WINDOWS,
        groups: G684450,
    },
    CatalogGame {
        app_id: 983870,
        title: "FOUNDRY",
        time_windows: COMMON_TIME_WINDOWS,
        groups: G983870,
    },
    CatalogGame {
        app_id: 1622900,
        title: "Star Trek: Infinite",
        time_windows: COMMON_TIME_WINDOWS,
        groups: G1622900,
    },
    CatalogGame {
        app_id: 1268590,
        title: "Millennia",
        time_windows: COMMON_TIME_WINDOWS,
        groups: G1268590,
    },
    CatalogGame {
        app_id: 604540,
        title: "Empire of Sin",
        time_windows: COMMON_TIME_WINDOWS,
        groups: G604540,
    },
    CatalogGame {
        app_id: 1380910,
        title: "Stardeus",
        time_windows: COMMON_TIME_WINDOWS,
        groups: G1380910,
    },
];
