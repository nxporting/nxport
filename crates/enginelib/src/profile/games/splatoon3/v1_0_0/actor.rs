// Actors and their components. Where Splatoon 3 1.0.0 keeps them.

use crate::guest::loader::GuestMemorySpace;
use crate::profile::engines::modulesystem;
use crate::profile::games::splatoon3;

pub(super) unsafe fn install(base: usize, mem_space: &mut GuestMemorySpace) {
    modulesystem::engine::actor::actor_mgr::AT.give(modulesystem::engine::actor::actor_mgr::At {
        instance: 0x57905b8,
        lists: &[],
        list_node: 0,
        register_call: 0x3c7e660,
        register: 0x3c88ad0,
        unregister_call: 0x3c7f7b8,
        unregister: 0x3c88c08,
        registry_lock: 0x3e99fd0,
        registry_unlock: 0x3e99ff0,
        registry_mutex: 0x20,
        registry_count: 0x4c0,
        registry_root: 0x40,
        node_left: 0x8,
        node_right: 0x10,
        actor_type_node: 0x138,
        actor_chain: 0x138,
        chain_next: 0x40,
    });
    modulesystem::engine::actor::actor_mgr::install(base, mem_space);
    // The actor's type name (a C string) and its position (read as floats ~800 times in main).
    modulesystem::engine::actor::actor::IDENTITY_AT.give(modulesystem::engine::actor::actor::IdentityAt {
        name: 0x1f8,
        position: 0x28c,
        // TotK 1.1.2's layout 0x28 lower (position +0x2b4 there); the code reads floats through +0x2ac.
        rotation: 0x298,
    });
    // ModelBind: component 3 (read by the actor transform update main+0xf76f78 through main+0x3d4ff54, calc
    // main+0x3d50af0), vtable main+0x57605c0; bound-to link +0x70 (its handle id +0x80), offset +0x40 (seen live on plaza
    // NPCs' phones), bone name +0x90, BindType +0x1a8, flags +0x1ac. Bind main+0x3d50280 (unbinds first) and unbind
    // main+0x3d4f760; its owners here, such as PlazaNpcPlayerHas main+0x2331484, bind once. Actor links as the link
    // getter main+0xf555c4 reads them: handle slot +0x8, id +0x10; a slot's actor +0x80, id +0x88; the actor's state +0x24,
    // states 7..11 going.
    modulesystem::engine::component::AT.give(modulesystem::engine::component::At { count: 0x200, table: 0x208, tell: None });
    {
        use crate::profile::engines::modulesystem::engine::component::model_bind;
        model_bind::AT.give(model_bind::At {
            slot: 3,
            vtable: 0x57605c0,
            bound: 0x70,
            bound_to: 0x80,
            offset: 0x40,
            bone: 0x90,
            bind_type: 0x1a8,
            flags: 0x1ac,
            bind: Ok((0x3d50280, 0x3d4f760)),
        });
        modulesystem::engine::actor::actor_link::AT.give(modulesystem::engine::actor::actor_link::At {
            slot: 0x8,
            id: 0x10,
            slot_actor: 0x80,
            slot_id: 0x88,
            actor_state: 0x24,
            going: 7..=11,
        });
    }
    modulesystem::engine::component::model_bind::ATTACHED.give(splatoon3::spl::player_custom_part::attached);
    modulesystem::engine::component::component_view::GAME_VIEWERS.give(&splatoon3::spl::gear_holder::VIEWERS);
    // Actors: state +0x24 (3 made, 4 awake; the delete main+0xf721b8 takes 4 and 5), PreActor +0x348, pause groups
    // +0x3cc / +0x3d0 (seen live: +0x3cc held the hash of Custom_ActorCalc), delete (actor, 0) as for gear items.
    modulesystem::engine::actor::actor::AT.give(modulesystem::engine::actor::actor::At {
        state: 0x24,
        state_made: 3,
        state_awake: 4,
        pre_actor: 0x348,
        pause_groups: [0x3cc, 0x3d0],
        request_delete: 0xf721b8,
        // The class of the actors' method table main+0x5540368, which the three derived from it check for too.
        class: Some(0x57905c8),
    });
}
