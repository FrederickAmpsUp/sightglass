// SPDX-FileCopyrightText: 2026 Frederick Ziola
//
// SPDX-License-Identifier: GPL-3.0-only

const MATERIAL_NONE = 0u;
const MATERIAL_REFLECTOR = 1u;
const MATERIAL_ABSORBER  = 2u;
const MATERIAL_REFRACTOR = 3u;
const MATERIAL_DIFFUSER  = 4u;
const MATERIAL_SENSOR    = 5u;

const REFRACTOR_IOR = 1.45;
const DISPERSION = 0.1;
fn get_ior(material: u32, channel: u32) -> f32 {
    switch material {
        case MATERIAL_REFRACTOR: {
            return REFRACTOR_IOR + select(
                select(0.0, -0.5*DISPERSION, channel == 0u),
                DISPERSION,
                channel == 2u
            );
        }
        default: {
            return 1.0;
        }
    }
}

fn is_transparent(material: u32) -> bool {
    switch material {
        case MATERIAL_NONE, MATERIAL_REFRACTOR: {
            return true;
        }
        default: {
            return false;
        }
    }
}
