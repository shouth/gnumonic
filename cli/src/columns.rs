// SPDX-License-Identifier: Apache-2.0
//
// How a column of the view may be written other than as a plain JSON array,
// to make the report smaller. This is part of the view's format: a reader of
// the view (web/src/data/columns.ts, which the page and scripts/data.mjs run
// on every part as they read it) must undo it before using the data, and
// whatever else reads a part sees only plain arrays after that.
//
// Delta coding
// ------------
//
// A column of integers is written as an object with one member, "$delta":
//
//     [5, 7, 7, 10]   is written as   {"$delta": [5, 2, 0, 3]}
//
// that is, its first value, then each value minus the one before it. The
// reader sums them back up. Nothing else in the view is an object whose only
// member is "$delta", so a reader needs no other knowledge of the view to
// find these columns: it replaces every such object, wherever it is, with the
// array it codes.
//
// It pays where neighbouring values are close: gzip then sees small, alike
// numbers instead of long, varied ones. Where they are not, it makes the part
// larger, so columns are delta-coded one by one, by marking the field where
// the struct is defined. Which columns may be:
//
// - Columns of structure: rows and ids whose order the table's own order
//   brings (a tree's parent rows, a name or key whose rows are together or
//   written in order).
// - Columns of measurements (times, counts) only where the table's order is
//   by that column, so that it only goes up or down (the functions of a pass,
//   by time). A measurement that is merely often close to the one before is
//   left as it is, whatever it would save: its coded form would mean nothing.
//
// A column that may be, and that pays (measure the size of a whole report
// before and after), is marked at its field:
//
//     #[serde(serialize_with = "crate::columns::delta")]
//     parent: Vec<i64>,
//
// A field so marked is coded in every part that struct is written to, so that
// a part's shape never depends on its data.
//
// Values and differences must fit in an i64 and, for the page, be exact in a
// JavaScript number (below 2^53 in size); the view's values (times in
// nanoseconds, rows, ids) are far from that.

use serde::Serializer;
use serde::ser::{SerializeMap, SerializeSeq};

/// Integers that can be delta-coded.
pub trait Integer: Copy {
    fn wide(self) -> i128;
}

macro_rules! integer {
    ($($t:ty),*) => {$(impl Integer for $t {
        fn wide(self) -> i128 {
            i128::from(self)
        }
    })*};
}
integer!(i32, i64, u32, u64);

/// Writes a column delta-coded: `{"$delta": [first, second - first, ...]}`.
/// For `#[serde(serialize_with = "crate::columns::delta")]`.
pub fn delta<S: Serializer, T: Integer>(column: &[T], s: S) -> Result<S::Ok, S::Error> {
    let mut map = s.serialize_map(Some(1))?;
    map.serialize_entry("$delta", &Deltas(column))?;
    map.end()
}

/// The differences of a column, written as they are taken.
struct Deltas<'a, T>(&'a [T]);

impl<T: Integer> serde::Serialize for Deltas<'_, T> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut seq = s.serialize_seq(Some(self.0.len()))?;
        let mut before = 0i128;
        for &value in self.0 {
            let value = value.wide();
            let step = i64::try_from(value - before).map_err(|_| {
                serde::ser::Error::custom("a delta-coded column's step does not fit in an i64")
            })?;
            seq.serialize_element(&step)?;
            before = value;
        }
        seq.end()
    }
}

#[cfg(test)]
mod tests {
    use serde::Serialize;

    #[derive(Serialize)]
    struct Columns {
        #[serde(serialize_with = "super::delta")]
        rows: Vec<u64>,
        #[serde(serialize_with = "super::delta")]
        signed: Vec<i64>,
        #[serde(serialize_with = "super::delta")]
        empty: Vec<u32>,
        plain: Vec<u64>,
    }

    #[test]
    fn columns_are_written_as_their_first_value_and_differences() {
        let c = Columns {
            rows: vec![5, 7, 7, 10, 3],
            signed: vec![-1, 4, -6],
            empty: vec![],
            plain: vec![1, 2],
        };
        assert_eq!(
            serde_json::to_string(&c).unwrap(),
            r#"{"rows":{"$delta":[5,2,0,3,-7]},"signed":{"$delta":[-1,5,-10]},"empty":{"$delta":[]},"plain":[1,2]}"#
        );
    }

    #[test]
    fn the_largest_times_are_coded_exactly() {
        #[derive(Serialize)]
        struct Big {
            #[serde(serialize_with = "super::delta")]
            ns: Vec<u64>,
        }
        let big = Big {
            ns: vec![0, u64::from(u32::MAX) * 1000, 1],
        };
        let json = serde_json::to_value(&big).unwrap();
        let steps: Vec<i64> = serde_json::from_value(json["ns"]["$delta"].clone()).unwrap();
        let mut sum = 0i64;
        let back: Vec<u64> = steps
            .iter()
            .map(|d| {
                sum += d;
                sum as u64
            })
            .collect();
        assert_eq!(back, big.ns);
    }
}
