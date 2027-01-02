# x86-64 Windows. Only what Noctivue cannot express today:
# the entry point, one writable data block, raw division and fmod.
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

    .globl noctivue_rt_checked_sdiv
noctivue_rt_checked_sdiv:          # rcx / rdx
    test rdx, rdx
    jz noctivue_rt_div_by_zero_tail
    cmp rdx, -1                    # MIN / -1 wraps instead of faulting
    je 1f
    mov rax, rcx
    mov r8, rdx
    cqo
    idiv r8
    ret
1:  mov rax, rcx
    neg rax
    ret

    .globl noctivue_rt_checked_srem
noctivue_rt_checked_srem:
    test rdx, rdx
    jz noctivue_rt_div_by_zero_tail
    cmp rdx, -1
    je 1f
    mov rax, rcx
    mov r8, rdx
    cqo
    idiv r8
    mov rax, rdx
    ret
1:  xor eax, eax
    ret

    .globl noctivue_rt_checked_udiv
noctivue_rt_checked_udiv:
    test rdx, rdx
    jz noctivue_rt_div_by_zero_tail
    mov rax, rcx
    mov r8, rdx
    xor edx, edx
    div r8
    ret

    .globl noctivue_rt_checked_urem
noctivue_rt_checked_urem:
    test rdx, rdx
    jz noctivue_rt_div_by_zero_tail
    mov rax, rcx
    mov r8, rdx
    xor edx, edx
    div r8
    mov rax, rdx
    ret

noctivue_rt_div_by_zero_tail:      # stack is unchanged, so tail jump
    jmp noctivue_rt_div_by_zero

# Exact floating remainder (C fmod): xmm0 % xmm1.
    .globl noctivue_rt_frem
noctivue_rt_frem:
    sub rsp, 24
    movsd qword ptr [rsp], xmm0
    movsd qword ptr [rsp + 8], xmm1
    fld qword ptr [rsp + 8]
    fld qword ptr [rsp]
2:  fprem
    fnstsw ax
    test ax, 0x400
    jnz 2b
    fstp qword ptr [rsp]
    fstp st(0)
    movsd xmm0, qword ptr [rsp]
    add rsp, 24
    ret

    .bss
    .p2align 4
nv_global_block:
    .zero 512
