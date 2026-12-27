//! Verify the external OPC Foundation mock's COM interface tables independently
//! of its registered categories. QueryInterface does not test DA 3 method calls.
#![cfg(windows)]

use opc_classic_types::{ComObject, ErrorCode, Guid};
use opc_classic_utils::ComApartment;
use opc_da_abi::{
    IOPCAsyncIO2, IOPCAsyncIO3, IOPCBrowse, IOPCBrowseServerAddressSpace, IOPCGroupStateMgt,
    IOPCGroupStateMgt2, IOPCItemIO, IOPCItemMgt, IOPCItemProperties, IOPCItemSamplingMgt,
    IOPCSyncIO, IOPCSyncIO2,
};
use opc_da_bindings::client::{DaClient, GroupOptions};
use windows_core::Interface;

fn check_interface<T: Interface>(object: &ComObject, expected: ErrorCode) {
    let id = T::IID;
    let iid = Guid::new(id.data1, id.data2, id.data3, id.data4);
    let actual = match object.query_interface(&iid) {
        Ok(_) => ErrorCode::OK,
        Err(error) => error.code(),
    };
    let name = std::any::type_name::<T>();
    println!("QueryInterface({name}) = {actual}");
    assert_eq!(actual, expected, "QueryInterface({name})");
}

#[test]
#[ignore = "requires a registered external DA mock, DA_TEST_PROGID and OPCLOOK_DA_MOCK=2 or 3"]
fn external_mock_interfaces() {
    let prog_id = std::env::var("DA_TEST_PROGID").expect("supply the registered mock ProgID");
    assert!(!prog_id.trim().is_empty());
    // The unmodified DA 2.05a mock must reject each DA 3 IID specifically with
    // E_NOINTERFACE. Activation, marshaling and other RPC errors are failures.
    let da3 = match std::env::var("OPCLOOK_DA_MOCK").as_deref() {
        Ok("2") => ErrorCode::NO_INTERFACE,
        Ok("3") => ErrorCode::OK,
        _ => panic!("set OPCLOOK_DA_MOCK to 2 or 3"),
    };
    let apartment = ComApartment::mta().expect("initialize MTA");
    let client = DaClient::connect_prog_id(&apartment, &prog_id)
        .unwrap_or_else(|error| panic!("connect to {prog_id}: {error}"));
    let server = client.object();
    check_interface::<IOPCBrowseServerAddressSpace>(&server, ErrorCode::OK);
    check_interface::<IOPCItemProperties>(&server, ErrorCode::OK);
    check_interface::<IOPCBrowse>(&server, da3);
    check_interface::<IOPCItemIO>(&server, da3);

    let group = client
        .add_group(GroupOptions::new("OPCLook interface probe"))
        .expect("AddGroup");
    {
        let object = group.object();
        check_interface::<IOPCItemMgt>(&object, ErrorCode::OK);
        check_interface::<IOPCSyncIO>(&object, ErrorCode::OK);
        check_interface::<IOPCAsyncIO2>(&object, ErrorCode::OK);
        check_interface::<IOPCGroupStateMgt>(&object, ErrorCode::OK);
        check_interface::<IOPCSyncIO2>(&object, da3);
        check_interface::<IOPCAsyncIO3>(&object, da3);
        check_interface::<IOPCGroupStateMgt2>(&object, da3);
        check_interface::<IOPCItemSamplingMgt>(&object, da3);
    }
    group.close(true).expect("RemoveGroup");
}
