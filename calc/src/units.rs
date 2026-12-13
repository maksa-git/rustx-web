#[derive(Clone, Copy)]
pub struct UnitDef {
    pub name: &'static str,
    pub symbol: &'static str,
    pub to_base_mul: f64,
    pub to_base_add: f64,
}

impl UnitDef {
    const fn lin(name: &'static str, symbol: &'static str, factor: f64) -> Self {
        Self {
            name,
            symbol,
            to_base_mul: factor,
            to_base_add: 0.0,
        }
    }

    const fn affine(name: &'static str, symbol: &'static str, mul: f64, add: f64) -> Self {
        Self {
            name,
            symbol,
            to_base_mul: mul,
            to_base_add: add,
        }
    }
}

pub struct UnitCategory {
    pub name: &'static str,
    pub units: &'static [UnitDef],
}

pub const CATEGORIES: &[UnitCategory] = &[
    UnitCategory {
        name: "Length",
        units: &[
            UnitDef::lin("Nanometer", "nm", 1e-9),
            UnitDef::lin("Micrometer", "um", 1e-6),
            UnitDef::lin("Millimeter", "mm", 1e-3),
            UnitDef::lin("Centimeter", "cm", 1e-2),
            UnitDef::lin("Decimeter", "dm", 0.1),
            UnitDef::lin("Meter", "m", 1.0),
            UnitDef::lin("Kilometer", "km", 1000.0),
            UnitDef::lin("Inch", "in", 0.0254),
            UnitDef::lin("Foot", "ft", 0.3048),
            UnitDef::lin("Yard", "yd", 0.9144),
            UnitDef::lin("Mile", "mi", 1609.344),
            UnitDef::lin("Nautical Mile", "nmi", 1852.0),
            UnitDef::lin("Astronomical Unit", "AU", 1.495978707e11),
            UnitDef::lin("Light Year", "ly", 9.4607304725808e15),
        ],
    },
    UnitCategory {
        name: "Mass",
        units: &[
            UnitDef::lin("Microgram", "ug", 1e-9),
            UnitDef::lin("Milligram", "mg", 1e-6),
            UnitDef::lin("Carat", "ct", 0.0002),
            UnitDef::lin("Gram", "g", 1e-3),
            UnitDef::lin("Kilogram", "kg", 1.0),
            UnitDef::lin("Metric Ton", "t", 1000.0),
            UnitDef::lin("Grain", "gr", 6.479891e-5),
            UnitDef::lin("Ounce", "oz", 0.028349523125),
            UnitDef::lin("Troy Ounce", "ozt", 0.0311034768),
            UnitDef::lin("Pound", "lb", 0.45359237),
            UnitDef::lin("Stone", "st", 6.35029318),
            UnitDef::lin("US Ton", "ton", 907.18474),
        ],
    },
    UnitCategory {
        name: "Temp",
        units: &[
            UnitDef::affine("Celsius", "C", 1.0, 273.15),
            UnitDef::affine("Fahrenheit", "F", 5.0 / 9.0, 273.15 - 32.0 * 5.0 / 9.0),
            UnitDef::affine("Kelvin", "K", 1.0, 0.0),
            UnitDef::affine("Rankine", "R", 5.0 / 9.0, 0.0),
        ],
    },
    UnitCategory {
        name: "Data",
        units: &[
            UnitDef::lin("Bit", "b", 0.125),
            UnitDef::lin("Byte", "B", 1.0),
            UnitDef::lin("Kilobyte (SI)", "KB", 1000.0),
            UnitDef::lin("Megabyte (SI)", "MB", 1_000_000.0),
            UnitDef::lin("Gigabyte (SI)", "GB", 1_000_000_000.0),
            UnitDef::lin("Terabyte (SI)", "TB", 1_000_000_000_000.0),
            UnitDef::lin("Kibibyte", "KiB", 1024.0),
            UnitDef::lin("Mebibyte", "MiB", 1_048_576.0),
            UnitDef::lin("Gibibyte", "GiB", 1_073_741_824.0),
            UnitDef::lin("Tebibyte", "TiB", 1_099_511_627_776.0),
        ],
    },
    UnitCategory {
        name: "Data Rate",
        units: &[
            UnitDef::lin("Bit/sec", "bps", 1.0),
            UnitDef::lin("Kilobit/s", "Kbps", 1000.0),
            UnitDef::lin("Megabit/s", "Mbps", 1_000_000.0),
            UnitDef::lin("Gigabit/s", "Gbps", 1_000_000_000.0),
            UnitDef::lin("Byte/sec", "B/s", 8.0),
            UnitDef::lin("Kilobyte/s", "KB/s", 8000.0),
            UnitDef::lin("Megabyte/s", "MB/s", 8_000_000.0),
            UnitDef::lin("Gigabyte/s", "GB/s", 8_000_000_000.0),
            UnitDef::lin("Mebibyte/s", "MiB/s", 8_388_608.0),
        ],
    },
    UnitCategory {
        name: "Time",
        units: &[
            UnitDef::lin("Nanosecond", "ns", 1e-9),
            UnitDef::lin("Microsecond", "us", 1e-6),
            UnitDef::lin("Millisecond", "ms", 1e-3),
            UnitDef::lin("Second", "s", 1.0),
            UnitDef::lin("Minute", "min", 60.0),
            UnitDef::lin("Hour", "h", 3600.0),
            UnitDef::lin("Day", "d", 86400.0),
            UnitDef::lin("Week", "wk", 604800.0),
            UnitDef::lin("Month (avg)", "mo", 2_629_746.0),
            UnitDef::lin("Year (avg)", "yr", 31_556_952.0),
        ],
    },
    UnitCategory {
        name: "Area",
        units: &[
            UnitDef::lin("Sq Millimeter", "mm2", 1e-6),
            UnitDef::lin("Sq Centimeter", "cm2", 1e-4),
            UnitDef::lin("Sq Meter", "m2", 1.0),
            UnitDef::lin("Hectare", "ha", 10000.0),
            UnitDef::lin("Sq Kilometer", "km2", 1_000_000.0),
            UnitDef::lin("Sq Inch", "in2", 0.00064516),
            UnitDef::lin("Sq Foot", "ft2", 0.09290304),
            UnitDef::lin("Sq Yard", "yd2", 0.83612736),
            UnitDef::lin("Acre", "ac", 4046.8564224),
            UnitDef::lin("Sq Mile", "mi2", 2_589_988.110336),
        ],
    },
    UnitCategory {
        name: "Volume",
        units: &[
            UnitDef::lin("Milliliter", "mL", 1e-6),
            UnitDef::lin("Liter", "L", 1e-3),
            UnitDef::lin("Cubic Meter", "m3", 1.0),
            UnitDef::lin("Cubic Inch", "in3", 1.6387064e-5),
            UnitDef::lin("Cubic Foot", "ft3", 0.028316846592),
            UnitDef::lin("US Teaspoon", "tsp", 4.92892159375e-6),
            UnitDef::lin("US Tablespoon", "tbsp", 1.478676478125e-5),
            UnitDef::lin("US Fluid Oz", "fl oz", 2.95735295625e-5),
            UnitDef::lin("US Cup", "cup", 2.365882365e-4),
            UnitDef::lin("US Pint", "pt", 4.73176473e-4),
            UnitDef::lin("US Gallon", "gal", 3.785411784e-3),
        ],
    },
    UnitCategory {
        name: "Speed",
        units: &[
            UnitDef::lin("Meter/sec", "m/s", 1.0),
            UnitDef::lin("Kilometer/hr", "km/h", 1.0 / 3.6),
            UnitDef::lin("Mile/hr", "mph", 0.44704),
            UnitDef::lin("Foot/sec", "ft/s", 0.3048),
            UnitDef::lin("Knot", "kn", 1852.0 / 3600.0),
            UnitDef::lin("Mach (sea)", "Ma", 340.29),
        ],
    },
    UnitCategory {
        name: "Pressure",
        units: &[
            UnitDef::lin("Pascal", "Pa", 1.0),
            UnitDef::lin("Kilopascal", "kPa", 1000.0),
            UnitDef::lin("Megapascal", "MPa", 1_000_000.0),
            UnitDef::lin("Hectopascal", "hPa", 100.0),
            UnitDef::lin("Bar", "bar", 100_000.0),
            UnitDef::lin("Atmosphere", "atm", 101_325.0),
            UnitDef::lin("Torr / mmHg", "Torr", 101_325.0 / 760.0),
            UnitDef::lin("PSI", "psi", 6894.757293168),
        ],
    },
    UnitCategory {
        name: "Energy",
        units: &[
            UnitDef::lin("Joule", "J", 1.0),
            UnitDef::lin("Kilojoule", "kJ", 1000.0),
            UnitDef::lin("Megajoule", "MJ", 1_000_000.0),
            UnitDef::lin("Calorie", "cal", 4.184),
            UnitDef::lin("Kilocalorie", "kcal", 4184.0),
            UnitDef::lin("Watt-hour", "Wh", 3600.0),
            UnitDef::lin("Kilowatt-hour", "kWh", 3_600_000.0),
            UnitDef::lin("Electronvolt", "eV", 1.602176634e-19),
            UnitDef::lin("BTU", "BTU", 1055.05585262),
        ],
    },
    UnitCategory {
        name: "Power",
        units: &[
            UnitDef::lin("Milliwatt", "mW", 1e-3),
            UnitDef::lin("Watt", "W", 1.0),
            UnitDef::lin("Kilowatt", "kW", 1000.0),
            UnitDef::lin("Megawatt", "MW", 1_000_000.0),
            UnitDef::lin("Horsepower (mech)", "hp", 745.699871582),
            UnitDef::lin("Horsepower (metric)", "PS", 735.49875),
            UnitDef::lin("BTU/hour", "BTU/h", 0.29307107017),
        ],
    },
    UnitCategory {
        name: "Angle",
        units: &[
            UnitDef::lin("Radian", "rad", 1.0),
            UnitDef::lin("Degree", "deg", std::f64::consts::PI / 180.0),
            UnitDef::lin("Gradian", "grad", std::f64::consts::PI / 200.0),
            UnitDef::lin("Arcminute", "arcmin", std::f64::consts::PI / 10800.0),
            UnitDef::lin("Arcsecond", "arcsec", std::f64::consts::PI / 648000.0),
            UnitDef::lin("Revolution", "rev", std::f64::consts::TAU),
        ],
    },
    UnitCategory {
        name: "Frequency",
        units: &[
            UnitDef::lin("Hertz", "Hz", 1.0),
            UnitDef::lin("Kilohertz", "kHz", 1e3),
            UnitDef::lin("Megahertz", "MHz", 1e6),
            UnitDef::lin("Gigahertz", "GHz", 1e9),
            UnitDef::lin("RPM", "rpm", 1.0 / 60.0),
        ],
    },
];

pub fn convert(cat_idx: usize, from_idx: usize, to_idx: usize, value: f64) -> f64 {
    let Some(cat) = CATEGORIES.get(cat_idx) else {
        return value;
    };
    let Some(from) = cat.units.get(from_idx) else {
        return value;
    };
    let Some(to) = cat.units.get(to_idx) else {
        return value;
    };
    let base = value * from.to_base_mul + from.to_base_add;
    (base - to.to_base_add) / to.to_base_mul
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_all_categories_and_affine_temp() {
        assert_eq!(CATEGORIES.len(), 14);
        let total: usize = CATEGORIES.iter().map(|c| c.units.len()).sum();
        assert!(total >= 120, "expected >= 120 units, got {}", total);
        assert!((convert(2, 0, 1, 0.0) - 32.0).abs() < 1e-9);
        assert!((convert(2, 0, 1, -40.0) - (-40.0)).abs() < 1e-9);
        assert!((convert(2, 0, 2, 100.0) - 373.15).abs() < 1e-9);
        assert!((convert(3, 6, 1, 1.0) - 1024.0).abs() < 1e-9);
        assert!((convert(3, 2, 1, 1.0) - 1000.0).abs() < 1e-9);
        assert!((convert(0, 6, 5, 1.0) - 1000.0).abs() < 1e-9);
    }
}
