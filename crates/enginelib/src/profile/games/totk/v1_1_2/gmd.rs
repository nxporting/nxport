// The game data manager. Where TotK 1.1.2 keeps them.

use crate::profile::engines::modulesystem;

pub(super) fn give() {
    // GameDataMgr: static main+0x471e6b8 (GOT main+0x462b038); its Bool setter queues (main+0xac1434), the getter
    // main+0x11aefa8 reads; names hash with main+0x688b3c. DebugParam.IsRequestedResetGimmick is read by the Main sequence's
    // selector (main+0x1087d6c) each frame in play, which runs ResetGimmickImpl and clears it after (test save, Hateno:
    // the ResetGimmick pause held about 140 frames, then the flag read false).
    modulesystem::gmd::game_data_mgr::AT.give(modulesystem::gmd::game_data_mgr::At { instance: 0x471e6b8, hash: 0x688b3c, set_bool: 0xac1434, get_bool: 0x11aefa8 });
}
