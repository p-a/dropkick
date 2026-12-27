// Original Dropkick example: pseudocommands, macros, namespaces, and scoping
BasicUpstart2(main)

.namespace Helpers {
    .function nextArg(arg) {
        .if (arg.getType() == AT_IMMEDIATE) .return CmdArgument(arg.getType(), >arg.getValue())
        .return CmdArgument(arg.getType(), arg.getValue() + 1)
    }

    .pseudocommand @mov src : dst {
        lda src
        sta dst
    }

    .pseudocommand @mov16 src : dst {
        lda src
        sta dst
        lda nextArg(src)
        sta nextArg(dst)
    }
}

        * = $1000 "Program"
main: {
        mov #BLACK : $d020
        mov #DARK_GRAY : $d021
        mov16 #message : copyLoop.srcPtr+1
        jsr copyLoop
        jmp *
}

copyLoop: {
        ldx #0
srcPtr: lda $ffff,x
        beq done
        sta $0400,x
        inx
        bne srcPtr
done:   rts
}

message:
        .encoding "screencode_mixed"
        .text "hello from dropkick!"
        .byte 0
