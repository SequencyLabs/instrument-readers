#[path = "../common/mod.rs"]
mod common;

#[path = "../support/netcdf_builder.rs"]
mod netcdf_builder;

mod andi_export;
mod andi_sources_and_times;
mod andi_types_and_names;
mod bruker_cleaning;
mod bruker_document;
mod bruker_openlab_and_detect;
mod goldens;
mod ir_uv_cleaning;
mod jcamp_nmr_2d_export;
mod jcamp_nmr_export;
mod jcamp_spectrum_export;
mod lab_readers;
mod masshunter_binary;
mod masshunter_cleaning;
mod masshunter_profile;
mod mnova_cleaning;
mod ole_and_shimadzu;
mod thermo_cleaning;
mod thermo_document;
mod typed_documents;
mod waters_cleaning;
