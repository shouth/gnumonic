// SPDX-License-Identifier: Apache-2.0
//
// Tables as Rust structs of columns, each column a vector of one type, and
// what they are in Arrow: their schema, with what each table and column means
// (the field's "description"), which Parquet keeps.
//
// A table is declared with `table!`; the doc comments become the descriptions,
// which `gnumonic schema` shows.

use std::sync::Arc;

use datafusion::arrow::array::{
    ArrayRef, BooleanArray, Float64Array, Int32Array, Int64Array, ListBuilder, StringArray,
    StringBuilder,
};
use datafusion::arrow::datatypes::{DataType, Field, Schema, SchemaRef};

/// A column's values, as a vector of one of these types.
pub trait Column {
    fn data_type() -> DataType;
    fn nullable() -> bool;
    fn array(&self) -> ArrayRef;
}

macro_rules! primitive {
    ($t:ty, $array:ty, $dt:expr) => {
        impl Column for Vec<$t> {
            fn data_type() -> DataType {
                $dt
            }
            fn nullable() -> bool {
                false
            }
            fn array(&self) -> ArrayRef {
                Arc::new(<$array>::from(self.clone()))
            }
        }
        impl Column for Vec<Option<$t>> {
            fn data_type() -> DataType {
                $dt
            }
            fn nullable() -> bool {
                true
            }
            fn array(&self) -> ArrayRef {
                Arc::new(<$array>::from(self.clone()))
            }
        }
    };
}

primitive!(i64, Int64Array, DataType::Int64);
primitive!(i32, Int32Array, DataType::Int32);
primitive!(f64, Float64Array, DataType::Float64);
primitive!(bool, BooleanArray, DataType::Boolean);

impl Column for Vec<String> {
    fn data_type() -> DataType {
        DataType::Utf8
    }
    fn nullable() -> bool {
        false
    }
    fn array(&self) -> ArrayRef {
        Arc::new(StringArray::from_iter_values(self))
    }
}

impl Column for Vec<Option<String>> {
    fn data_type() -> DataType {
        DataType::Utf8
    }
    fn nullable() -> bool {
        true
    }
    fn array(&self) -> ArrayRef {
        Arc::new(self.iter().map(Option::as_deref).collect::<StringArray>())
    }
}

impl Column for Vec<Vec<String>> {
    fn data_type() -> DataType {
        DataType::List(Arc::new(Field::new("item", DataType::Utf8, true)))
    }
    fn nullable() -> bool {
        false
    }
    fn array(&self) -> ArrayRef {
        let mut builder = ListBuilder::new(StringBuilder::new());
        for list in self {
            for s in list {
                builder.values().append_value(s);
            }
            builder.append(true);
        }
        Arc::new(builder.finish())
    }
}

/// What a table is, for `gnumonic schema` and the Parquet files.
pub struct TableDoc {
    pub name: &'static str,
    pub doc: &'static str,
    pub schema: fn() -> SchemaRef,
}

/// The description of a table or a column in Arrow's metadata.
pub const DESCRIPTION: &str = "description";

pub fn field(name: &str, data_type: DataType, nullable: bool, doc: &str) -> Field {
    let field = Field::new(name, data_type, nullable);
    match doc.trim() {
        "" => field,
        doc => field.with_metadata(datafusion::arrow::datatypes::Metadata::from(
            std::collections::HashMap::from([(DESCRIPTION.to_owned(), doc.to_owned())]),
        )),
    }
}

pub fn schema(fields: Vec<Field>, doc: &str) -> SchemaRef {
    Arc::new(
        Schema::new(fields).with_metadata(datafusion::arrow::datatypes::Metadata::from(
            std::collections::HashMap::from([(DESCRIPTION.to_owned(), doc.trim().to_owned())]),
        )),
    )
}

/// Joins the lines of a doc comment.
pub fn doc(lines: &[&str]) -> String {
    lines
        .iter()
        .map(|l| l.trim())
        .collect::<Vec<_>>()
        .join(" ")
        .trim()
        .to_owned()
}

/// Declares a table: a struct with a vector per column, its schema with the
/// descriptions of its doc comments, and its rows as a record batch.
macro_rules! table {
    (
        $(#[doc = $tdoc:literal])*
        $Name:ident $name:literal {
            $(
                $(#[doc = $cdoc:literal])*
                $col:ident : $ty:ty
            ),* $(,)?
        }
    ) => {
        $(#[doc = $tdoc])*
        #[derive(Default, Debug, Clone)]
        pub struct $Name {
            $( pub $col: Vec<$ty>, )*
        }

        impl $Name {
            pub const NAME: &'static str = $name;

            pub fn doc() -> String {
                $crate::db::table::doc(&[$($tdoc),*])
            }

            pub fn schema() -> datafusion::arrow::datatypes::SchemaRef {
                use $crate::db::table::Column;
                $crate::db::table::schema(
                    vec![$(
                        $crate::db::table::field(
                            stringify!($col),
                            <Vec<$ty> as Column>::data_type(),
                            <Vec<$ty> as Column>::nullable(),
                            &$crate::db::table::doc(&[$($cdoc),*]),
                        ),
                    )*],
                    &Self::doc(),
                )
            }

            pub const DOC: $crate::db::table::TableDoc = $crate::db::table::TableDoc {
                name: $name,
                doc: concat!($($tdoc, " "),*),
                schema: Self::schema,
            };

            pub fn batch(&self) -> datafusion::arrow::array::RecordBatch {
                use $crate::db::table::Column;
                let lens: &[usize] = &[$(self.$col.len()),*];
                assert!(lens.windows(2).all(|w| w[0] == w[1]), "{}: columns of different lengths", $name);
                datafusion::arrow::array::RecordBatch::try_new(
                    Self::schema(),
                    vec![$( self.$col.array() ),*],
                )
                .expect($name)
            }

            #[allow(dead_code)]
            pub fn append(&mut self, other: Self) {
                $( self.$col.extend(other.$col); )*
            }
        }
    };
}

pub(crate) use table;
