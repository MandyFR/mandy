// Leonida's checks between a value another player sent and a call into the title: included into
// `hook.rs`. Written for Leonida.
//
// The title trusts what its own scripts pass it. A vehicle's model given to the function that makes
// a character, or a weather past the end of its table, is read as what it is not and takes the game
// down, or worse. So a model's kind is read from the title's own table first.

/// The kinds of model the title keeps in the low bits of a model's record.
const MODEL_KIND_VEHICLE: u8 = 5;
const MODEL_KIND_PED: u8 = 6;
/// Kinds that are not a plain object: an interior, a vehicle, a character, a composite.
const MODEL_KINDS_NOT_OBJECT: [u8; 4] = [2, MODEL_KIND_VEHICLE, MODEL_KIND_PED, 7];

/// The kind of the model with this index, or `None` if the title has no such model or its table
/// cannot be read.
fn model_kind(base: u64, rvas: &RvaTable, model_id: u32) -> Option<u8> {
    let idx = model_id & 0x3F_FFFF;
    if idx == 0x3F_FFFF
        || rvas.model_info_bitset == 0
        || rvas.model_info_array == 0
        || rvas.model_info_stride == 0
    {
        return None;
    }
    let bits = trainer::safe_read::<u64>((base + rvas.model_info_bitset) as usize)?;
    let array = trainer::safe_read::<u64>((base + rvas.model_info_array) as usize)?;
    let stride = trainer::safe_read::<u32>((base + rvas.model_info_stride) as usize)?;
    if bits < 0x10000 || array < 0x10000 || !(8..=128).contains(&stride) {
        return None;
    }
    let used = trainer::safe_read::<u8>((bits + u64::from(idx >> 3)) as usize)?;
    if used & (1 << (idx & 7)) == 0 {
        return None;
    }
    let info =
        trainer::safe_read::<u64>((array + u64::from(idx) * u64::from(stride)) as usize)?;
    if info < 0x10000 {
        return None;
    }
    trainer::safe_read::<u8>((info + rvas.model_info_type_byte) as usize).map(|b| b & 7)
}

fn is_ped_model(base: u64, rvas: &RvaTable, model_id: u32) -> bool {
    model_kind(base, rvas, model_id) == Some(MODEL_KIND_PED)
}

fn is_vehicle_model(base: u64, rvas: &RvaTable, model_id: u32) -> bool {
    model_kind(base, rvas, model_id) == Some(MODEL_KIND_VEHICLE)
}

fn is_object_model(base: u64, rvas: &RvaTable, model_id: u32) -> bool {
    model_kind(base, rvas, model_id).is_some_and(|k| !MODEL_KINDS_NOT_OBJECT.contains(&k))
}

/// Whether the title's weather table has this entry; it is indexed without a check.
fn is_weather_index(base: u64, rvas: &RvaTable, id: i32) -> bool {
    rvas.weather_struct != 0
        && trainer::safe_read::<u32>((base + rvas.weather_struct) as usize)
            .is_some_and(|count| count <= 512 && u32::try_from(id).is_ok_and(|id| id < count))
}

/// The most props the others' shared maps may put in this game: the title's object pool is shared
/// with the city itself.
const MAX_SHARED_PROPS: usize = 400;

fn shared_props_have_room() -> bool {
    SPOONER_STATE.try_lock().is_ok_and(|s| s.entities.len() < MAX_SHARED_PROPS)
}

/// A player's name for the title's map: `~` and `<` start a command or a tag there.
fn native_label_text(name: &str) -> String {
    name.chars().filter(|c| !matches!(c, '~' | '<' | '>')).collect()
}

#[cfg(test)]
mod leonida_model_tests {
    use super::*;

    /// A model table of three: 0 a vehicle, 1 a character, 2 an object; 3 is unused.
    fn table() -> (Vec<u64>, RvaTable, u64) {
        // [0] bitset ptr, [1] array ptr, [2] stride, [3] bitset, [4..8] array, [8..14] records,
        // [14] the weather count.
        let mut m = vec![0u64; 16];
        let at = m.as_ptr() as u64;
        m[0] = at + 3 * 8;
        m[1] = at + 4 * 8;
        m[2] = 8;
        m[3] = 0b0111;
        for (i, kind) in [5u64, 6, 1].into_iter().enumerate() {
            m[4 + i] = at + (8 + i as u64) * 8;
            m[8 + i] = 0xF8 | kind;
        }
        m[14] = 12;
        let base = at - 0x1000;
        let rvas = RvaTable {
            model_info_bitset: 0x1000,
            model_info_array: 0x1008,
            model_info_stride: 0x1010,
            model_info_type_byte: 0,
            weather_struct: 0x1000 + 14 * 8,
            ..RvaTable::default()
        };
        (m, rvas, base)
    }

    #[test]
    fn a_model_is_only_made_as_what_it_is() {
        let (_m, rvas, base) = table();
        assert!(is_vehicle_model(base, &rvas, 0) && !is_ped_model(base, &rvas, 0));
        assert!(is_ped_model(base, &rvas, 1) && !is_vehicle_model(base, &rvas, 1));
        assert!(is_object_model(base, &rvas, 2) && !is_ped_model(base, &rvas, 2));
        assert!(!is_object_model(base, &rvas, 0) && !is_object_model(base, &rvas, 1));
        for id in [3, 7, 0x3F_FFFF, u32::MAX] {
            assert_eq!(model_kind(base, &rvas, id), None, "{id:#x}");
        }
    }

    #[test]
    fn a_weather_past_the_table_is_none() {
        let (_m, rvas, base) = table();
        assert!(is_weather_index(base, &rvas, 0) && is_weather_index(base, &rvas, 11));
        for id in [12, 63, i32::MAX, -1] {
            assert!(!is_weather_index(base, &rvas, id), "{id}");
        }
    }

    #[test]
    fn a_name_on_the_map_holds_no_command() {
        assert_eq!(native_label_text("~r~<b>Zoé</b>"), "rbZoé/b");
    }
}
