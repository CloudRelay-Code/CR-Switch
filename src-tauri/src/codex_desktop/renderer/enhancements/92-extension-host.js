

  function crsComposerEditorFrom(target) {
    const editor = target?.closest?.("[data-codex-composer], .ProseMirror, [contenteditable=true]");
    return editor && !isExtensionUiNode(editor) ? editor : null;
  }


  function crsClearComposer(editor) {
    editor.focus();
    document.execCommand("selectAll");
    document.execCommand("delete");
  }
