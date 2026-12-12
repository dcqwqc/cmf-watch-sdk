#![no_std]
#![no_main]

use wp2_stub::StubHeader;

#[unsafe(link_section = ".header")]
#[used]
static HEADER: StubHeader = wp2_stub::HEADER;
