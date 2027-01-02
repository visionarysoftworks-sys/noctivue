# x86-64 Windows. The entry point, writable global block, and string-address
# glue are the only assembly-level runtime helpers.
    .intel_syntax noprefix
    .text

    .globl nv_start
nv_start:
    sub rsp, 40
    call noctivue_rt_init
    call noctivue_main
    xor ecx, ecx
    call noctivue_rt_exit
    int3

# Address of 512 zeroed bytes: the runtime's only mutable global storage.
    .globl noct_globals
noct_globals:
    lea rax, [rip + nv_global_block]
    ret

# String literal header passed straight back as an address.
    .globl noct_addr
noct_addr:
    mov rax, rcx
    ret

    .bss
    .p2align 4
nv_global_block:
    .zero 512
