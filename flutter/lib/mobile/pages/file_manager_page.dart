import 'dart:async';
import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_breadcrumb/flutter_breadcrumb.dart';
import 'package:flutter_hbb/models/file_model.dart';
import 'package:get/get.dart';

import '../../common.dart';
import '../../common/widgets/dialog.dart';
import '../../consts.dart';
import '../../models/platform_model.dart';
import '../../utils/android_documents.dart';

class FileManagerPage extends StatefulWidget {
  FileManagerPage(
      {Key? key,
      required this.id,
      this.loginMethod = '',
      this.password,
      this.isSharedPassword,
      this.forceRelay})
      : super(key: key);
  final String id;
  final String loginMethod;
  final String? password;
  final bool? isSharedPassword;
  final bool? forceRelay;

  @override
  State<StatefulWidget> createState() => _FileManagerPageState();
}

enum SelectMode { local, remote, none }

extension SelectModeEq on SelectMode {
  bool eq(bool? currentIsLocal) {
    if (currentIsLocal == null) {
      return false;
    }
    if (currentIsLocal) {
      return this == SelectMode.local;
    } else {
      return this == SelectMode.remote;
    }
  }
}

extension SelectModeExt on Rx<SelectMode> {
  void toggle(bool currentIsLocal) {
    switch (value) {
      case SelectMode.local:
        value = SelectMode.none;
        break;
      case SelectMode.remote:
        value = SelectMode.none;
        break;
      case SelectMode.none:
        if (currentIsLocal) {
          value = SelectMode.local;
        } else {
          value = SelectMode.remote;
        }
        break;
    }
  }
}

class _FileManagerPageState extends State<FileManagerPage> {
  final model = gFFI.fileModel;
  final selectMode = SelectMode.none.obs;

  var showLocal = true;

  FileController get currentFileController =>
      showLocal ? model.localController : model.remoteController;
  FileDirectory get currentDir => currentFileController.directory.value;
  DirectoryOptions get currentOptions => currentFileController.options.value;
  final _uniqueKey = UniqueKey();

  Future<T> _runAndroidDocumentPicker<T>(Future<T> Function() action) async {
    gFFI.ffiModel.beginAndroidDocumentPicker();
    try {
      return await action();
    } finally {
      gFFI.ffiModel.endAndroidDocumentPicker();
    }
  }

  Future<void> _importFiles() async {
    var imported = 0;
    var failed = false;
    final importController = currentFileController;
    final importDirectory = currentDir.path;
    final importIsWindows = currentOptions.isWindows;
    try {
      final selectedFiles = await _runAndroidDocumentPicker(() =>
          gFFI.invokeMethodWithResult<List<dynamic>>(
              AndroidChannel.kPickImportFiles));
      if (selectedFiles == null || selectedFiles.isEmpty) return;

      for (final selected in selectedFiles) {
        final uri = (selected as Map<dynamic, dynamic>)['uri'] as String?;
        final selectedName = selected['name'] as String?;
        final name = selectedName?.replaceAll('\\', '/').split('/').last;
        if (uri == null ||
            name == null ||
            !PathUtil.validName(name, importIsWindows)) {
          failed = true;
          continue;
        }
        final destination =
          PathUtil.join(importDirectory, name, importIsWindows);
        var overwrite = false;
        if (await File(destination).exists()) {
          final overwriteResult = await model.showFileConfirmDialog(
              translate('Overwrite'), destination, false, false);
          if (overwriteResult == false) break;
          if (overwriteResult != true) continue;
          overwrite = true;
        }
        try {
          final success = await gFFI.invokeMethod(
              AndroidChannel.kImportFile,
              {'uri': uri, 'path': destination, 'overwrite': overwrite});
          if (success == true) {
            imported++;
          } else {
            failed = true;
          }
        } catch (e) {
          failed = true;
          debugPrint('Failed to import $name: $e');
        }
      }
    } catch (e) {
      failed = true;
      debugPrint('Failed to select files for import: $e');
    }
    await importController.refresh();
    if (failed) {
      showToast(translate('Failed'));
    } else if (imported > 0) {
      showToast(translate('Successful'));
    }
  }

  Future<void> _changeLocalStorage({required bool workspace}) async {
    try {
      final path = workspace
          ? await AndroidDocuments.workspace()
          : (await AndroidDocuments.selectFolder())?['path'] as String?;
      if (path == null || !mounted) return;
      final previousHome = model.localController.homePath;
      model.localController.homePath = path;
      try {
        if (await model.localController.openDirectory(path, isBack: true)) {
          model.localController.history.clear();
        } else {
          model.localController.homePath = previousHome;
        }
      } catch (_) {
        model.localController.homePath = previousHome;
        rethrow;
      }
    } catch (error) {
      showToast(error.toString());
    }
  }

  Future<void> _exportFile(Entry entry) async {
    try {
      final exported = await _runAndroidDocumentPicker(() => gFFI
          .invokeMethod(AndroidChannel.kExportFile, {'path': entry.path}));
      if (exported == true) {
        showToast(translate('Successful'));
      }
    } catch (e) {
      debugPrint('Failed to export ${entry.name}: $e');
      showToast(translate('Failed'));
    }
  }

  Future<void> _importFolder() async {
    final importController = currentFileController;
    final importDirectory = currentDir.path;
    final importIsWindows = currentOptions.isWindows;
    try {
      final picked = await _runAndroidDocumentPicker(() =>
          gFFI.invokeMethodWithResult<Map<dynamic, dynamic>>(
              AndroidChannel.kPickImportDirectory));
      if (picked == null || picked.isEmpty) return;
      final uri = picked['uri'] as String?;
      final name =
          (picked['name'] as String?)?.replaceAll('\\', '/').split('/').last;
      if (uri == null ||
          name == null ||
          name == '.' ||
          name == '..' ||
          !PathUtil.validName(name, importIsWindows)) {
        showToast(translate('Failed'));
        return;
      }
      final destination = PathUtil.join(importDirectory, name, importIsWindows);
      final destinationType = await FileSystemEntity.type(destination);
      var overwrite = false;
      if (destinationType == FileSystemEntityType.directory) {
        final overwriteResult = await model.showFileConfirmDialog(
            translate('Overwrite'), destination, false, false);
        if (overwriteResult != true) return;
        overwrite = true;
      } else if (destinationType != FileSystemEntityType.notFound) {
        showToast(translate('Failed'));
        return;
      }
      final success = await gFFI.invokeMethod(AndroidChannel.kImportDirectory,
          {'uri': uri, 'path': destination, 'overwrite': overwrite});
      if (success == true) {
        showToast(translate('Successful'));
      } else {
        showToast(translate('Failed'));
      }
    } catch (e) {
      debugPrint('Failed to import folder: $e');
      showToast(translate('Failed'));
    }
    await importController.refresh();
  }

  Future<void> _exportItems(SelectedItems items) async {
    await _exportPaths(items.items.map((e) => e.path));
  }

  Future<void> _exportLogs() async {
    final String home;
    try {
      home = await AndroidDocuments.workspace();
    } catch (error) {
      showToast(error.toString());
      return;
    }
    final appDir = PathUtil.join(home, appName, false);
    final paths = [
      PathUtil.join(appDir, 'Logs', false),
      PathUtil.join(appDir, 'ScreenRecord', false),
    ].where((p) => File(p).existsSync() || Directory(p).existsSync()).toList();
    await _exportPaths(paths, includeDocumentLogs: true);
  }

  Future<void> _exportPaths(Iterable<String> paths,
      {bool includeDocumentLogs = false}) async {
    try {
      final result = await _runAndroidDocumentPicker(() => gFFI
              .invokeMethodWithResult<Map<dynamic, dynamic>>(
                  AndroidChannel.kExportFiles, {
            'paths': paths.toList(),
            if (includeDocumentLogs) 'documentLogs': true,
          }));
      if (result == null) return;
      final exported = result['exported'] as int? ?? 0;
      final failed = result['failed'] as int? ?? 0;
      if (includeDocumentLogs && exported > 0 && failed > 0) {
        showToast('${translate('Successful')}: $exported, '
            '${translate('Failed')}: $failed');
      } else if (failed > 0 || (includeDocumentLogs && exported == 0)) {
        showToast(translate('Failed'));
      } else if (exported > 0) {
        showToast(translate('Successful'));
      }
    } catch (e) {
      debugPrint('Failed to export paths: $e');
      showToast(translate('Failed'));
    }
  }

  @override
  void initState() {
    super.initState();
    gFFI.start(widget.id,
        isFileTransfer: true,
        loginMethod: widget.loginMethod,
        password: widget.password,
        isSharedPassword: widget.isSharedPassword,
        forceRelay: widget.forceRelay);
    WidgetsBinding.instance.addPostFrameCallback((_) {
      gFFI.dialogManager
          .showLoading(translate('Connecting...'), onCancel: closeConnection);
    });
    gFFI.ffiModel.updateEventListener(gFFI.sessionId, widget.id);
    WakelockManager.enable(_uniqueKey);
  }

  @override
  void dispose() {
    model.close().whenComplete(() {
      gFFI.close();
      gFFI.dialogManager.dismissAll();
      WakelockManager.disable(_uniqueKey);
    });
    model.jobController.clear();
    super.dispose();
  }

  void _showCreateFolderDialog(FileController targetController) {
    final targetDir = targetController.directory.value;
    final targetOptions = targetController.options.value;
    final name = TextEditingController();
    String? errorText;
    gFFI.dialogManager.show((setState, close, context) {
      name.addListener(() {
        if (errorText != null) {
          setState(() {
            errorText = null;
          });
        }
      });
      return CustomAlertDialog(
          title: Text(translate("Create Folder")),
          content: Column(
            mainAxisSize: MainAxisSize.min,
            children: [
              TextFormField(
                decoration: InputDecoration(
                  labelText: translate("Please enter the folder name"),
                  errorText: errorText,
                ),
                controller: name,
              ).workaroundFreezeLinuxMint(),
            ],
          ),
          actions: [
            dialogButton("Cancel",
                onPressed: () => close(false), isOutline: true),
            dialogButton("OK", onPressed: () {
              if (name.value.text.isNotEmpty) {
                if (!PathUtil.validName(
                    name.value.text, targetOptions.isWindows)) {
                  setState(() {
                    errorText = translate("Invalid folder name");
                  });
                  return;
                }
                targetController.createDir(PathUtil.join(
                    targetDir.path, name.value.text, targetOptions.isWindows));
                close();
              }
            })
          ]);
    });
  }

  void _handlePaneMenuAction(bool isLocalPane, String v) {
    setState(() => showLocal = isLocalPane);
    final targetController =
        isLocalPane ? model.localController : model.remoteController;
    if (v == 'workspace' || v == 'choose_folder') {
      _changeLocalStorage(workspace: v == 'workspace');
    } else if (v == "refresh") {
      targetController.refresh();
    } else if (v == "import") {
      _importFiles();
    } else if (v == "import_folder") {
      _importFolder();
    } else if (v == "export_logs") {
      _exportLogs();
    } else if (v == "select") {
      model.localController.selectedItems.clear();
      model.remoteController.selectedItems.clear();
      if (selectMode.value.eq(isLocalPane)) {
        selectMode.value = SelectMode.none;
      } else {
        selectMode.value = isLocalPane ? SelectMode.local : SelectMode.remote;
      }
      setState(() {});
    } else if (v == "folder") {
      _showCreateFolderDialog(targetController);
    } else if (v == "hidden") {
      targetController.toggleShowHidden();
    }
  }

  Widget _buildTransferActionBar() {
    return Obx(() {
      final localSelected = model.localController.selectedItems;
      final remoteSelected = model.remoteController.selectedItems;
      final localCount = localSelected.items.length;
      final remoteCount = remoteSelected.items.length;
      final canSend = SelectedItems.valid(localSelected.items);
      final canReceive = SelectedItems.valid(remoteSelected.items);
      final isDark = Theme.of(context).brightness == Brightness.dark;

      return Container(
        padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 6),
        decoration: BoxDecoration(
          color: isDark ? const Color(0xFF1E222B) : const Color(0xFFF5F7FC),
          border: Border(
            bottom: BorderSide(
              color: isDark ? const Color(0xFF2D3340) : const Color(0xFFE2E8F0),
            ),
          ),
        ),
        child: Row(
          children: [
            Expanded(
              child: SizedBox(
                height: 34,
                child: ElevatedButton(
                  style: ButtonStyle(
                    elevation: WidgetStateProperty.all(0),
                    padding: WidgetStateProperty.all(
                        const EdgeInsets.symmetric(horizontal: 10)),
                    backgroundColor: WidgetStateProperty.all(MyTheme.accent),
                    foregroundColor: WidgetStateProperty.all(Colors.white),
                    shape: WidgetStateProperty.all(
                      RoundedRectangleBorder(
                        borderRadius: BorderRadius.circular(8),
                      ),
                    ),
                  ),
                  onPressed: canSend
                      ? () {
                          final otherSideData =
                              model.localController.getOtherSideDirectoryData();
                          model.localController
                              .sendFiles(localSelected, otherSideData);
                          localSelected.clear();
                          selectMode.value = SelectMode.none;
                          setState(() {});
                        }
                      : null,
                  child: Row(
                    mainAxisAlignment: MainAxisAlignment.center,
                    mainAxisSize: MainAxisSize.min,
                    children: [
                      Flexible(
                        child: Text(
                          localCount > 0
                              ? '${translate('Send')} ($localCount)'
                              : translate('Send'),
                          overflow: TextOverflow.ellipsis,
                          style: const TextStyle(
                            color: Colors.white,
                            fontSize: 13,
                            fontWeight: FontWeight.w500,
                          ),
                        ),
                      ),
                      const SizedBox(width: 4),
                      const Icon(Icons.chevron_right_rounded,
                          size: 18, color: Colors.white),
                    ],
                  ),
                ),
              ),
            ),
            const SizedBox(width: 8),
            Expanded(
              child: SizedBox(
                height: 34,
                child: ElevatedButton(
                  style: ButtonStyle(
                    elevation: WidgetStateProperty.all(0),
                    padding: WidgetStateProperty.all(
                        const EdgeInsets.symmetric(horizontal: 10)),
                    backgroundColor: WidgetStateProperty.all(MyTheme.accent),
                    foregroundColor: WidgetStateProperty.all(Colors.white),
                    shape: WidgetStateProperty.all(
                      RoundedRectangleBorder(
                        borderRadius: BorderRadius.circular(8),
                      ),
                    ),
                  ),
                  onPressed: canReceive
                      ? () {
                          final otherSideData = model.remoteController
                              .getOtherSideDirectoryData();
                          model.remoteController
                              .sendFiles(remoteSelected, otherSideData);
                          remoteSelected.clear();
                          selectMode.value = SelectMode.none;
                          setState(() {});
                        }
                      : null,
                  child: Row(
                    mainAxisAlignment: MainAxisAlignment.center,
                    mainAxisSize: MainAxisSize.min,
                    children: [
                      const Icon(Icons.chevron_left_rounded,
                          size: 18, color: Colors.white),
                      const SizedBox(width: 4),
                      Flexible(
                        child: Text(
                          remoteCount > 0
                              ? '${translate('Receive')} ($remoteCount)'
                              : translate('Receive'),
                          overflow: TextOverflow.ellipsis,
                          style: const TextStyle(
                            color: Colors.white,
                            fontSize: 13,
                            fontWeight: FontWeight.w500,
                          ),
                        ),
                      ),
                    ],
                  ),
                ),
              ),
            ),
          ],
        ),
      );
    });
  }

  @override
  Widget build(BuildContext context) => WillPopScope(
      onWillPop: () async {
        final hasSelection = selectMode.value != SelectMode.none ||
            model.localController.selectedItems.items.isNotEmpty ||
            model.remoteController.selectedItems.items.isNotEmpty;
        if (hasSelection) {
          model.localController.selectedItems.clear();
          model.remoteController.selectedItems.clear();
          selectMode.value = SelectMode.none;
          setState(() {});
        } else {
          currentFileController.goBack();
        }
        return false;
      },
      child: Scaffold(
        appBar: AppBar(
          backgroundColor: MyTheme.accent,
          foregroundColor: Colors.white,
          leading: IconButton(
              icon: const Icon(Icons.close),
              onPressed: () => clientClose(gFFI.sessionId, gFFI)),
          centerTitle: true,
          title: Text(
            translate('Transfer file'),
            style: const TextStyle(
              color: Colors.white,
              fontSize: 16,
              fontWeight: FontWeight.w600,
            ),
          ),
          actions: [
            IconButton(
              tooltip: translate("Refresh File"),
              icon: const Icon(Icons.refresh),
              onPressed: () {
                model.localController.refresh();
                model.remoteController.refresh();
              },
            ),
          ],
        ),
        body: Column(
          children: [
            _buildTransferActionBar(),
            Expanded(
              child: Row(
                children: [
                  Expanded(
                    child: FileManagerView(
                      controller: model.localController,
                      otherController: model.remoteController,
                      selectMode: selectMode,
                      isActivePane: showLocal,
                      onActivate: () {
                        if (!showLocal) setState(() => showLocal = true);
                      },
                      onMenuSelected: (v) => _handlePaneMenuAction(true, v),
                      onSelectionChanged: () => setState(() {}),
                    ),
                  ),
                  VerticalDivider(
                    width: 1,
                    thickness: 1,
                    color: Theme.of(context).brightness == Brightness.dark
                        ? const Color(0xFF2D3340)
                        : const Color(0xFFE5E7EB),
                  ),
                  Expanded(
                    child: FileManagerView(
                      controller: model.remoteController,
                      otherController: model.localController,
                      selectMode: selectMode,
                      isActivePane: !showLocal,
                      onActivate: () {
                        if (showLocal) setState(() => showLocal = false);
                      },
                      onMenuSelected: (v) => _handlePaneMenuAction(false, v),
                      onSelectionChanged: () => setState(() {}),
                    ),
                  ),
                ],
              ),
            ),
          ],
        ),
        bottomSheet: bottomSheet(),
      ));

  Widget? bottomSheet() {
    return Obx(() {
      final selectedItems = getActiveSelectedItems();
      final jobTable = model.jobController.jobTable;
      final hasSelection =
          selectedItems != null && selectedItems.items.isNotEmpty;

      if (selectMode.value != SelectMode.none || hasSelection) {
        final isSelectedLocal = selectedItems?.isLocal ??
            (selectMode.value == SelectMode.local);
        final targetController =
            isSelectedLocal ? model.localController : model.remoteController;
        final targetDir = targetController.directory.value;
        final localLabel =
            " [${isSelectedLocal ? translate("Local") : translate("Remote")}]";
        final selectedItemsLen =
            "${selectedItems?.items.length ?? 0} ${translate("items")}";
        final singleEntry =
            selectedItems != null && selectedItems.items.length == 1
                ? selectedItems.items.single
                : null;
        final canRename = singleEntry != null &&
            !singleEntry.isDrive &&
            versionCmp(gFFI.ffiModel.pi.version, "1.3.0") >= 0;

        return BottomSheetBody(
          leading: const Icon(Icons.check, color: Colors.white),
          title: translate("Selected"),
          text: selectedItemsLen + localLabel,
          onCanceled: () {
            model.localController.selectedItems.clear();
            model.remoteController.selectedItems.clear();
            selectMode.value = SelectMode.none;
            setState(() {});
          },
          actions: [
            if (isAndroid &&
                !AndroidDocuments.isPath(targetDir.path) &&
                isSelectedLocal &&
                hasSelection) ...[
              if (singleEntry != null && singleEntry.isFile)
                IconButton(
                  tooltip: translate("Save as"),
                  icon: const Icon(Icons.save_alt, color: Colors.white),
                  onPressed: () => _exportFile(singleEntry),
                )
              else
                IconButton(
                  tooltip: translate("Export"),
                  icon: const Icon(Icons.drive_folder_upload,
                      color: Colors.white),
                  onPressed: () => _exportItems(selectedItems),
                ),
            ],
            if (canRename)
              IconButton(
                tooltip: translate("Rename"),
                icon: const Icon(Icons.edit_outlined, color: Colors.white),
                onPressed: () {
                  targetController.renameAction(singleEntry, isSelectedLocal);
                },
              ),
            IconButton(
              tooltip: translate("Delete"),
              icon: const Icon(Icons.delete_forever, color: Colors.white),
              onPressed: hasSelection
                  ? () async {
                      await targetController.removeAction(selectedItems);
                      selectedItems.items.clear();
                      selectMode.value = SelectMode.none;
                      setState(() {});
                    }
                  : null,
            ),
          ],
        );
      }

      if (jobTable.isEmpty) {
        return Offstage();
      }

      // Find the first job that is in progress (the one actually transferring data)
      // Rust backend processes jobs sequentially, so the first inProgress job is the active one
      final activeJob = jobTable
              .firstWhereOrNull((job) => job.state == JobState.inProgress) ??
          jobTable.last;

      switch (activeJob.state) {
        case JobState.inProgress:
          return BottomSheetBody(
            leading: const SizedBox(
              width: 22,
              height: 22,
              child: CircularProgressIndicator(
                color: Colors.white,
                strokeWidth: 2.5,
              ),
            ),
            title: translate("Waiting"),
            text: "${readableFileSize(activeJob.speed)}/s",
            onCanceled: () {
              model.jobController.cancelJob(activeJob.id);
              jobTable.clear();
            },
          );
        case JobState.done:
          return BottomSheetBody(
            leading: const Icon(Icons.check, color: Colors.white),
            title: "${translate("Successful")}!",
            text: activeJob.display(),
            onCanceled: () => jobTable.clear(),
          );
        case JobState.error:
          return BottomSheetBody(
            leading: const Icon(Icons.error, color: Colors.white),
            title: "${translate("Error")}!",
            text: "",
            onCanceled: () => jobTable.clear(),
          );
        case JobState.none:
          break;
        case JobState.paused:
          // TODO: Handle this case.
          break;
      }
      return Offstage();
    });
  }

  SelectedItems? getActiveSelectedItems() {
    final localSelectedItems = model.localController.selectedItems;
    final remoteSelectedItems = model.remoteController.selectedItems;

    if (localSelectedItems.items.isNotEmpty &&
        remoteSelectedItems.items.isNotEmpty) {
      // assert unreachable
      debugPrint("Wrong SelectedItems state, reset");
      localSelectedItems.clear();
      remoteSelectedItems.clear();
    }

    if (localSelectedItems.items.isEmpty && remoteSelectedItems.items.isEmpty) {
      return null;
    }

    if (localSelectedItems.items.length > remoteSelectedItems.items.length) {
      return localSelectedItems;
    } else {
      return remoteSelectedItems;
    }
  }
}

class FileManagerView extends StatefulWidget {
  final FileController controller;
  final FileController otherController;
  final Rx<SelectMode> selectMode;
  final bool isActivePane;
  final VoidCallback onActivate;
  final ValueChanged<String> onMenuSelected;
  final VoidCallback onSelectionChanged;

  FileManagerView({
    required this.controller,
    required this.otherController,
    required this.selectMode,
    required this.isActivePane,
    required this.onActivate,
    required this.onMenuSelected,
    required this.onSelectionChanged,
  });

  @override
  State<StatefulWidget> createState() => _FileManagerViewState();
}

class _FileManagerViewState extends State<FileManagerView> {
  final _listScrollController = ScrollController();
  final _breadCrumbScroller = ScrollController();
  final _platform = ''.obs;
  late final ascending = Rx<bool>(controller.sortAscending);
  StreamSubscription? _dirSub;

  bool get isLocal => widget.controller.isLocal;
  FileController get controller => widget.controller;
  SelectedItems get _selectedItems => widget.controller.selectedItems;

  @override
  void initState() {
    super.initState();
    _loadPlatform();
    _dirSub = controller.directory.listen((e) {
      breadCrumbScrollToEnd();
      if (!isLocal && _platform.value.isEmpty) {
        _loadPlatform();
      }
    });
  }

  @override
  void dispose() {
    _dirSub?.cancel();
    _listScrollController.dispose();
    _breadCrumbScroller.dispose();
    super.dispose();
  }

  void _loadPlatform() {
    if (isLocal) {
      if (isAndroid) {
        _platform.value = kPeerPlatformAndroid;
      } else if (isIOS || isMacOS) {
        _platform.value = kPeerPlatformMacOS;
      } else if (isWindows) {
        _platform.value = kPeerPlatformWindows;
      } else if (isLinux) {
        _platform.value = kPeerPlatformLinux;
      }
      return;
    }
    final piPlatform = gFFI.ffiModel.pi.platform;
    if (piPlatform.isNotEmpty) {
      _platform.value = piPlatform;
    }
    bind
        .sessionGetPlatform(sessionId: gFFI.sessionId, isRemote: true)
        .then((p) {
      if (mounted && p.isNotEmpty && _platform.value != p) {
        _platform.value = p;
      }
    }).catchError((_) {});
  }

  String _resolvedPlatform() {
    if (_platform.value.isNotEmpty) return _platform.value;
    if (!isLocal) {
      final piPlatform = gFFI.ffiModel.pi.platform;
      if (piPlatform.isNotEmpty) return piPlatform;
      if (controller.options.value.isWindows) return kPeerPlatformWindows;
    }
    return '';
  }

  Color _entryIconColor(
    BuildContext context, {
    required bool isFile,
    bool isSelected = false,
  }) {
    if (isSelected) return Colors.white;
    switch (_resolvedPlatform()) {
      case kPeerPlatformAndroid:
        return isFile ? const Color(0xFF4ADE80) : const Color(0xFF22C55E);
      case kPeerPlatformMacOS:
        return isFile ? const Color(0xFF60A5FA) : const Color(0xFF3B82F6);
      case kPeerPlatformWindows:
        return isFile ? const Color(0xFFE5A93C) : const Color(0xFFF4B400);
      case kPeerPlatformLinux:
        return isFile ? const Color(0xFFF28B66) : const Color(0xFFE95420);
      default:
        return Theme.of(context).iconTheme.color ?? const Color(0xFF6B7280);
    }
  }

  void _toggleEntrySelection(Entry entry) {
    widget.onActivate();
    widget.otherController.selectedItems.clear();
    if (_selectedItems.items.contains(entry)) {
      _selectedItems.remove(entry);
    } else {
      _selectedItems.add(entry);
    }
    if (_selectedItems.items.isEmpty &&
        widget.selectMode.value.eq(isLocal)) {
      widget.selectMode.value = SelectMode.none;
    }
    widget.onSelectionChanged();
    setState(() {});
  }

  @override
  Widget build(BuildContext context) {
    final isDark = Theme.of(context).brightness == Brightness.dark;
    return GestureDetector(
      behavior: HitTestBehavior.translucent,
      onTapDown: (_) => widget.onActivate(),
      child: Column(children: [
        headTools(),
        Expanded(child: Obx(() {
          final entries = controller.directory.value.entries;
          final showCheckBox = widget.selectMode.value != SelectMode.none &&
              widget.selectMode.value.eq(isLocal);
          return ListView.builder(
            controller: _listScrollController,
            padding: const EdgeInsets.only(top: 4, bottom: 80),
            itemCount: entries.length + 1,
            itemBuilder: (context, index) {
              if (index >= entries.length) {
                return listTail();
              }
              final entry = entries[index];
              final selected = _selectedItems.items.contains(entry);
              final sizeStr = entry.isFile
                  ? readableFileSize(entry.size.toDouble())
                  : "";
              final modified = entry.isDrive
                  ? ""
                  : entry.lastModified().toString().replaceAll(".000", "");
              final subtitleText = sizeStr.isNotEmpty
                  ? sizeStr
                  : (modified.length >= 16 ? modified.substring(5, 16) : modified);

              return InkWell(
                borderRadius: BorderRadius.circular(6),
                onTap: () {
                  widget.onActivate();
                  if (showCheckBox) {
                    if (!entry.isDrive) {
                      _toggleEntrySelection(entry);
                    }
                    return;
                  }
                  if (entry.isDirectory || entry.isDrive) {
                    controller.openDirectory(entry.path);
                  } else {
                    _toggleEntrySelection(entry);
                  }
                },
                onLongPress: entry.isDrive
                    ? null
                    : () {
                        widget.onActivate();
                        widget.otherController.selectedItems.clear();
                        if (!widget.selectMode.value.eq(isLocal)) {
                          _selectedItems.clear();
                          widget.selectMode.value =
                              isLocal ? SelectMode.local : SelectMode.remote;
                          _selectedItems.add(entry);
                        } else {
                          _toggleEntrySelection(entry);
                        }
                        widget.onSelectionChanged();
                        setState(() {});
                      },
                child: Container(
                  margin:
                      const EdgeInsets.symmetric(horizontal: 4, vertical: 2),
                  padding:
                      const EdgeInsets.symmetric(horizontal: 6, vertical: 6),
                  decoration: BoxDecoration(
                    color: selected
                        ? MyTheme.accent
                        : (isDark
                            ? Theme.of(context).cardColor
                            : const Color(0xFFF6F7FA)),
                    borderRadius: BorderRadius.circular(6),
                  ),
                  child: Row(
                    children: [
                      entry.isDrive
                          ? SizedBox(
                              width: 18,
                              height: 18,
                              child: Image(
                                image: iconHardDrive,
                                fit: BoxFit.scaleDown,
                                color: selected
                                    ? Colors.white
                                    : Theme.of(context)
                                        .iconTheme
                                        .color
                                        ?.withOpacity(0.75),
                              ),
                            )
                          : Icon(
                              entry.isFile
                                  ? Icons.description_rounded
                                  : Icons.folder_rounded,
                              size: 18,
                              color: _entryIconColor(
                                context,
                                isFile: entry.isFile,
                                isSelected: selected,
                              ),
                            ),
                      const SizedBox(width: 6),
                      Expanded(
                        child: Column(
                          crossAxisAlignment: CrossAxisAlignment.start,
                          mainAxisSize: MainAxisSize.min,
                          children: [
                            Text(
                              entry.name,
                              maxLines: 1,
                              overflow: TextOverflow.ellipsis,
                              style: TextStyle(
                                fontSize: 12.5,
                                fontWeight: FontWeight.w500,
                                color: selected ? Colors.white : null,
                              ),
                            ),
                            if (!entry.isDrive && subtitleText.isNotEmpty)
                              Text(
                                subtitleText,
                                maxLines: 1,
                                overflow: TextOverflow.ellipsis,
                                style: TextStyle(
                                  fontSize: 10.5,
                                  color: selected
                                      ? Colors.white70
                                      : MyTheme.darkGray,
                                ),
                              ),
                          ],
                        ),
                      ),
                      if (showCheckBox && !entry.isDrive)
                        Padding(
                          padding: const EdgeInsets.only(left: 4),
                          child: Icon(
                            selected
                                ? Icons.check_circle_rounded
                                : Icons.radio_button_unchecked_rounded,
                            size: 16,
                            color: selected
                                ? Colors.white
                                : const Color(0xFF9CA3AF),
                          ),
                        ),
                    ],
                  ),
                ),
              );
            },
          );
        }))
      ]),
    );
  }

  void breadCrumbScrollToEnd() {
    Future.delayed(Duration(milliseconds: 200), () {
      if (_breadCrumbScroller.hasClients) {
        _breadCrumbScroller.animateTo(
            _breadCrumbScroller.position.maxScrollExtent,
            duration: Duration(milliseconds: 200),
            curve: Curves.fastLinearToSlowEaseIn);
      }
    });
  }

  Widget _buildPaneMenuButton() {
    return Obx(() {
      final dir = controller.directory.value;
      final options = controller.options.value;
      final iconColor = Theme.of(context).iconTheme.color;
      return PopupMenuButton<String>(
        tooltip: "",
        padding: EdgeInsets.zero,
        constraints: const BoxConstraints(minWidth: 26, minHeight: 26),
        icon: Icon(Icons.more_vert, size: 17, color: iconColor),
        itemBuilder: (context) => [
          if (isAndroid && isLocal) ...[
            PopupMenuItem(
              value: 'workspace',
              child: Row(
                children: [
                  Icon(Icons.storage_outlined, color: iconColor),
                  const SizedBox(width: 6),
                  Text(translate('RustDesk storage')),
                ],
              ),
            ),
            PopupMenuItem(
              value: 'choose_folder',
              child: Row(
                children: [
                  Icon(Icons.folder_open_outlined, color: iconColor),
                  const SizedBox(width: 6),
                  Text('${translate('Other folders')}…'),
                ],
              ),
            ),
            const PopupMenuDivider(),
          ],
          PopupMenuItem(
            value: "refresh",
            child: Row(
              children: [
                Icon(Icons.refresh, color: iconColor),
                const SizedBox(width: 6),
                Text(translate("Refresh File")),
              ],
            ),
          ),
          if (isAndroid && isLocal && !AndroidDocuments.isPath(dir.path))
            PopupMenuItem(
              enabled: dir.path.isNotEmpty,
              value: "import",
              child: Row(
                children: [
                  Icon(Icons.add_to_drive, color: iconColor),
                  const SizedBox(width: 6),
                  Text(translate("Add")),
                ],
              ),
            ),
          if (isAndroid && isLocal && !AndroidDocuments.isPath(dir.path))
            PopupMenuItem(
              enabled: dir.path.isNotEmpty,
              value: "import_folder",
              child: Row(
                children: [
                  Icon(Icons.create_new_folder_outlined, color: iconColor),
                  const SizedBox(width: 6),
                  Text(translate("Import Folder")),
                ],
              ),
            ),
          if (isAndroid && isLocal)
            PopupMenuItem(
              enabled: dir.path.isNotEmpty,
              value: "export_logs",
              child: Row(
                children: [
                  Icon(Icons.article_outlined, color: iconColor),
                  const SizedBox(width: 6),
                  Text(translate("Export Logs")),
                ],
              ),
            ),
          PopupMenuItem(
            enabled: dir.path != "/",
            value: "select",
            child: Row(
              children: [
                Icon(Icons.check, color: iconColor),
                const SizedBox(width: 6),
                Text(translate("Multi Select")),
              ],
            ),
          ),
          PopupMenuItem(
            enabled: dir.path != "/",
            value: "folder",
            child: Row(
              children: [
                Icon(Icons.folder_outlined, color: iconColor),
                const SizedBox(width: 6),
                Text(translate("Create Folder")),
              ],
            ),
          ),
          PopupMenuItem(
            enabled: dir.path != "/",
            value: "hidden",
            child: Row(
              children: [
                Icon(
                  options.showHidden
                      ? Icons.check_box_outlined
                      : Icons.check_box_outline_blank,
                  color: iconColor,
                ),
                const SizedBox(width: 6),
                Text(translate("Show Hidden Files")),
              ],
            ),
          ),
          const PopupMenuDivider(),
          ...SortBy.values.map(
            (e) => PopupMenuItem<String>(
              value: 'sort:${e.index}',
              child: Row(
                children: [
                  Icon(
                    controller.sortBy.value == e
                        ? (ascending.value
                            ? Icons.arrow_upward
                            : Icons.arrow_downward)
                        : Icons.sort,
                    size: 18,
                    color: iconColor,
                  ),
                  const SizedBox(width: 6),
                  Text(translate(e.toString())),
                ],
              ),
            ),
          ),
        ],
        onSelected: (v) {
          if (v.startsWith('sort:')) {
            final idx = int.tryParse(v.substring(5));
            if (idx != null && idx >= 0 && idx < SortBy.values.length) {
              final sortBy = SortBy.values[idx];
              if (controller.sortBy.value == sortBy) {
                ascending.value = !controller.sortAscending;
              } else {
                ascending.value = true;
              }
              controller.changeSortStyle(sortBy, ascending: ascending.value);
            }
            return;
          }
          widget.onMenuSelected(v);
        },
      );
    });
  }

  Widget headTools() {
    final isDark = Theme.of(context).brightness == Brightness.dark;
    return Container(
      decoration: BoxDecoration(
        border: Border(
          bottom: BorderSide(
            color: widget.isActivePane
                ? MyTheme.accent.withOpacity(0.55)
                : (isDark ? const Color(0xFF2D3340) : const Color(0xFFE5E7EB)),
            width: widget.isActivePane ? 1.5 : 1,
          ),
        ),
      ),
      child: Column(
        mainAxisSize: MainAxisSize.min,
        children: [
          Padding(
            padding: const EdgeInsets.only(left: 6, right: 2, top: 4),
            child: Row(
              children: [
                Obx(() => Container(
                      width: 8,
                      height: 8,
                      decoration: BoxDecoration(
                        color: _entryIconColor(context, isFile: false),
                        shape: BoxShape.circle,
                      ),
                    )),
                const SizedBox(width: 5),
                Expanded(
                  child: Text(
                    translate(isLocal ? "Local" : "Remote"),
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                    style: const TextStyle(
                      fontSize: 12.5,
                      fontWeight: FontWeight.w600,
                    ),
                  ),
                ),
                SizedBox(
                  width: 26,
                  height: 26,
                  child: IconButton(
                    padding: EdgeInsets.zero,
                    iconSize: 16,
                    icon: const Icon(Icons.home_outlined),
                    onPressed: () {
                      widget.onActivate();
                      controller.goToHomeDirectory();
                    },
                  ),
                ),
                SizedBox(
                  width: 26,
                  height: 26,
                  child: IconButton(
                    padding: EdgeInsets.zero,
                    iconSize: 16,
                    icon: const Icon(Icons.arrow_upward_rounded),
                    onPressed: () {
                      widget.onActivate();
                      controller.goToParentDirectory();
                    },
                  ),
                ),
                SizedBox(
                  width: 26,
                  height: 26,
                  child: _buildPaneMenuButton(),
                ),
              ],
            ),
          ),
          SizedBox(
            height: 24,
            child: Padding(
              padding: const EdgeInsets.symmetric(horizontal: 6),
              child: Align(
                alignment: Alignment.centerLeft,
                child: Obx(() {
                  final home = controller.options.value.home;
                  final isWindows = controller.options.value.isWindows;
                  return BreadCrumb(
                    items: getPathBreadCrumbItems(
                      controller.shortPath,
                      isWindows,
                      () => controller.goToHomeDirectory(),
                      (list) {
                        var path = "";
                        if (home.startsWith(list[0])) {
                          for (var item in list) {
                            path = PathUtil.join(path, item, isWindows);
                          }
                        } else {
                          path += home;
                          for (var item in list) {
                            path = PathUtil.join(path, item, isWindows);
                          }
                        }
                        controller.openDirectory(path);
                      },
                    ),
                    divider: const Icon(Icons.chevron_right,
                        size: 13, color: Color(0xFF9CA3AF)),
                    overflow:
                        ScrollableOverflow(controller: _breadCrumbScroller),
                  );
                }),
              ),
            ),
          ),
        ],
      ),
    );
  }

  Widget listTail() => Obx(() => Padding(
        padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 8),
        child: Column(
          children: [
            Text(
              AndroidDocuments.displayPath(controller.directory.value.path),
              textAlign: TextAlign.center,
              style: const TextStyle(fontSize: 10.5, color: MyTheme.darkGray),
            ),
            const SizedBox(height: 2),
            Text(
              "${translate("Total")}: ${controller.directory.value.entries.length} ${translate("items")}",
              style: const TextStyle(fontSize: 10.5, color: MyTheme.darkGray),
            )
          ],
        ),
      ));

  List<BreadCrumbItem> getPathBreadCrumbItems(String shortPath, bool isWindows,
      void Function() onHome, void Function(List<String>) onPressed) {
    final list = PathUtil.split(shortPath, isWindows);
    final breadCrumbList = [
      BreadCrumbItem(
        content: InkWell(
          onTap: onHome,
          child: Padding(
            padding: const EdgeInsets.symmetric(horizontal: 2, vertical: 2),
            child: Text(
              '/',
              style: TextStyle(
                fontSize: 11.5,
                fontWeight: FontWeight.w600,
                color: MyTheme.accent,
              ),
            ),
          ),
        ),
      )
    ];
    breadCrumbList.addAll(list.asMap().entries.map((e) => BreadCrumbItem(
          content: InkWell(
            onTap: () => onPressed(list.sublist(0, e.key + 1)),
            child: Padding(
              padding: const EdgeInsets.symmetric(horizontal: 2, vertical: 2),
              child: Text(
                e.value,
                style: const TextStyle(
                  fontSize: 11.5,
                  color: MyTheme.accent,
                ),
              ),
            ),
          ),
        )));
    return breadCrumbList;
  }
}

class BottomSheetBody extends StatelessWidget {
  BottomSheetBody(
      {required this.leading,
      required this.title,
      required this.text,
      this.onCanceled,
      this.actions});

  final Widget leading;
  final String title;
  final String text;
  final VoidCallback? onCanceled;
  final List<IconButton>? actions;

  @override
  BottomSheet build(BuildContext context) {
    // ignore: no_leading_underscores_for_local_identifiers
    final _actions = List<IconButton>.from(actions ?? []);
    return BottomSheet(
      builder: (BuildContext context) {
        return Container(
            height: 62,
            alignment: Alignment.centerLeft,
            decoration: const BoxDecoration(
                color: MyTheme.accent,
                borderRadius: BorderRadius.vertical(top: Radius.circular(12))),
            child: Padding(
              padding: const EdgeInsets.symmetric(horizontal: 14),
              child: Row(
                children: [
                  leading,
                  const SizedBox(width: 12),
                  Expanded(
                    child: Column(
                      mainAxisAlignment: MainAxisAlignment.center,
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        Text(
                          title,
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          style: const TextStyle(
                            fontSize: 15,
                            fontWeight: FontWeight.w600,
                            color: Colors.white,
                          ),
                        ),
                        Text(
                          text,
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          style: const TextStyle(
                            fontSize: 12,
                            color: Colors.white70,
                          ),
                        ),
                      ],
                    ),
                  ),
                  Row(mainAxisSize: MainAxisSize.min, children: () {
                    _actions.add(IconButton(
                      icon: const Icon(Icons.cancel_outlined,
                          color: Colors.white),
                      onPressed: onCanceled,
                    ));
                    return _actions;
                  }())
                ],
              ),
            ));
      },
      onClosing: () {},
      enableDrag: false,
    );
  }
}
