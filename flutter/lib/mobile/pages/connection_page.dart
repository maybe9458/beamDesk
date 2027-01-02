import 'dart:async';

import 'package:auto_size_text_field/auto_size_text_field.dart';
import 'package:flutter/material.dart';
import 'package:flutter_hbb/common/formatter/id_formatter.dart';
import 'package:flutter_hbb/common/widgets/connection_page_title.dart';
import 'package:flutter_hbb/desktop/widgets/update_progress.dart';
import 'package:flutter_hbb/models/state_model.dart';
import 'package:get/get.dart';
import 'package:provider/provider.dart';
import 'package:url_launcher/url_launcher.dart';
import 'package:flutter_hbb/models/peer_model.dart';

import '../../common.dart';
import '../../common/widgets/beacon_home.dart';
import '../../common/widgets/login.dart';
import '../../common/widgets/peer_tab_page.dart';
import '../../common/widgets/autocomplete.dart';
import '../../consts.dart';
import '../../models/model.dart';
import '../../models/platform_model.dart';
import 'home_page.dart';

/// Connection page for connecting to a remote peer.
class ConnectionPage extends StatefulWidget implements PageShape {
  ConnectionPage({Key? key, required this.appBarActions}) : super(key: key);

  @override
  final icon = const Icon(Icons.connected_tv);

  @override
  final title = translate("Connection");

  @override
  final List<Widget> appBarActions;

  @override
  State<ConnectionPage> createState() => _ConnectionPageState();
}

/// State for the connection page.
class _ConnectionPageState extends State<ConnectionPage> {
  /// Controller for the id input bar.
  final _idController = IDTextEditingController();
  final RxBool _idEmpty = true.obs;

  final FocusNode _idFocusNode = FocusNode();
  final TextEditingController _idEditingController = TextEditingController();

  final AllPeersLoader _allPeersLoader = AllPeersLoader();

  StreamSubscription? _uniLinksSubscription;

  // https://github.com/flutter/flutter/issues/157244
  Iterable<Peer> _autocompleteOpts = [];

  _ConnectionPageState() {
    if (!isWeb) _uniLinksSubscription = listenUniLinks();
    _idController.addListener(() {
      _idEmpty.value = _idController.text.isEmpty;
    });
    Get.put<IDTextEditingController>(_idController);
  }

  @override
  void initState() {
    super.initState();
    _allPeersLoader.init(setState);
    _idFocusNode.addListener(onFocusChanged);
    if (_idController.text.isEmpty) {
      WidgetsBinding.instance.addPostFrameCallback((_) async {
        final lastRemoteId = await bind.mainGetLastRemoteId();
        if (lastRemoteId != _idController.id) {
          setState(() {
            _idController.id = lastRemoteId;
          });
        }
      });
    }
    Get.put<TextEditingController>(_idEditingController);
  }

  @override
  Widget build(BuildContext context) {
    Provider.of<FfiModel>(context);
    return Column(
      children: [
        if (!bind.isCustomClient() && !isIOS)
          Obx(() => _buildUpdateUI(stateGlobal.updateUrl.value)),
        _buildRemoteIDTextField(),
        Expanded(child: PeerTabPage()),
      ],
    ).marginOnly(top: 2, left: 10, right: 10);
  }

  /// Callback for the connect button.
  /// Connects to the selected peer.
  Future<void> onConnect() async {
    final id = _idController.id;
    if (!mounted) return;
    connect(context, id);
  }

  void onFocusChanged() {
    _idEmpty.value = _idEditingController.text.isEmpty;
    if (_idFocusNode.hasFocus) {
      if (_allPeersLoader.needLoad) {
        _allPeersLoader.getAllPeers();
      }

      final textLength = _idEditingController.value.text.length;
      // Select all to facilitate removing text, just following the behavior of address input of chrome.
      _idEditingController.selection =
          TextSelection(baseOffset: 0, extentOffset: textLength);
    }
  }

  /// UI for software update.
  /// If _updateUrl] is not empty, shows a button to update the software.
  Widget _buildUpdateUI(String updateUrl) {
    if (updateUrl.isEmpty) {
      return const SizedBox(height: 0);
    }
    final newVersion = bind.mainGetNewVersion();
    final label = newVersion.isEmpty
        ? translate('Download new version')
        : '${translate('Download new version')} ($newVersion)';
    return InkWell(
        onTap: () async {
          if (isAndroid) {
            handleUpdate(updateUrl);
            return;
          }
          await launchUrl(Uri.parse(updateUrl));
        },
        child: Container(
            alignment: AlignmentDirectional.center,
            width: double.infinity,
            color: beaconBlue,
            padding: const EdgeInsets.symmetric(vertical: 12),
            child: Text(label,
                style: const TextStyle(
                    color: Colors.white, fontWeight: FontWeight.bold))));
  }

  /// UI for the remote ID TextField.
  /// Search for a peer and connect to it if the id exists.
  Widget _buildRemoteIDTextField() {
    final field = RawAutocomplete<Peer>(
      optionsBuilder: (TextEditingValue textEditingValue) {
        if (textEditingValue.text == '') {
          _autocompleteOpts = const Iterable<Peer>.empty();
        } else if (_allPeersLoader.peers.isEmpty &&
            !_allPeersLoader.isPeersLoaded) {
          Peer emptyPeer = Peer(
            id: '',
            username: '',
            hostname: '',
            alias: '',
            platform: '',
            tags: [],
            hash: '',
            password: '',
            forceAlwaysRelay: false,
            rdpPort: '',
            rdpUsername: '',
            loginName: '',
            device_group_name: '',
            note: '',
          );
          _autocompleteOpts = [emptyPeer];
        } else {
          String textWithoutSpaces = textEditingValue.text.replaceAll(" ", "");
          if (int.tryParse(textWithoutSpaces) != null) {
            textEditingValue = TextEditingValue(
              text: textWithoutSpaces,
              selection: textEditingValue.selection,
            );
          }
          String textToFind = textEditingValue.text.toLowerCase();

          _autocompleteOpts = _allPeersLoader.peers
              .where((peer) =>
                  peer.id.toLowerCase().contains(textToFind) ||
                  peer.username.toLowerCase().contains(textToFind) ||
                  peer.hostname.toLowerCase().contains(textToFind) ||
                  peer.alias.toLowerCase().contains(textToFind))
              .toList();
          _allPeersLoader.queryOnlines(_autocompleteOpts);
        }
        return _autocompleteOpts;
      },
      focusNode: _idFocusNode,
      textEditingController: _idEditingController,
      fieldViewBuilder: (BuildContext context,
          TextEditingController fieldTextEditingController,
          FocusNode fieldFocusNode,
          VoidCallback onFieldSubmitted) {
        updateTextAndPreserveSelection(
            fieldTextEditingController, _idController.text);
        return AutoSizeTextField(
          controller: fieldTextEditingController,
          focusNode: fieldFocusNode,
          minFontSize: 14,
          autocorrect: false,
          enableSuggestions: false,
          keyboardType: TextInputType.visiblePassword,
          // keyboardType: TextInputType.number,
          onChanged: (String text) {
            _idController.id = text;
          },
          style: const TextStyle(fontSize: 17, fontWeight: FontWeight.w500),
          decoration: InputDecoration(
            hintText: translate('Enter Remote ID'),
            hintStyle: const TextStyle(fontSize: 14),
            isDense: true,
            contentPadding:
                const EdgeInsets.symmetric(horizontal: 10, vertical: 10),
            border: OutlineInputBorder(borderRadius: BorderRadius.circular(7)),
            suffixIcon: Obx(() => _idEmpty.value
                ? const SizedBox.shrink()
                : IconButton(
                    tooltip:
                        MaterialLocalizations.of(context).deleteButtonTooltip,
                    constraints: const BoxConstraints(minWidth: 32, minHeight: 32),
                    padding: EdgeInsets.zero,
                    onPressed: () {
                      _idController.clear();
                      fieldTextEditingController.clear();
                    },
                    icon: const Icon(Icons.clear, size: 17),
                  )),
          ),
          inputFormatters: [IDTextInputFormatter()],
          onSubmitted: (_) {
            onConnect();
          },
        );
      },
      onSelected: (option) {
        setState(() {
          _idController.id = option.id;
          FocusScope.of(context).unfocus();
        });
      },
      optionsViewBuilder: (BuildContext context,
          AutocompleteOnSelected<Peer> onSelected, Iterable<Peer> options) {
        options = _autocompleteOpts;
        double maxHeight = options.length * 50;
        if (options.length == 1) {
          maxHeight = 52;
        } else if (options.length == 3) {
          maxHeight = 146;
        } else if (options.length == 4) {
          maxHeight = 193;
        }
        maxHeight = maxHeight.clamp(0, 200);
        return Align(
            alignment: Alignment.topLeft,
            child: Container(
                decoration: BoxDecoration(
                  boxShadow: [
                    BoxShadow(
                      color: Colors.black.withOpacity(0.3),
                      blurRadius: 5,
                      spreadRadius: 1,
                    ),
                  ],
                ),
                child: ClipRRect(
                    borderRadius: BorderRadius.circular(5),
                    child: Material(
                        elevation: 4,
                        child: ConstrainedBox(
                            constraints: BoxConstraints(
                              maxHeight: maxHeight,
                              maxWidth: 320,
                            ),
                            child: _allPeersLoader.peers.isEmpty &&
                                    !_allPeersLoader.isPeersLoaded
                                ? Container(
                                    height: 80,
                                    child: Center(
                                        child: CircularProgressIndicator(
                                      strokeWidth: 2,
                                    )))
                                : ListView(
                                    padding: EdgeInsets.only(top: 5),
                                    children: options
                                        .map((peer) => AutocompletePeerTile(
                                            onSelect: () => onSelected(peer),
                                            peer: peer))
                                        .toList(),
                                  ))))));
      },
    );
    final showSideCoast = MediaQuery.sizeOf(context).width >= 340 &&
        !(isWeb && MediaQuery.sizeOf(context).width >= 760);
    final rightColumn = Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      mainAxisSize: MainAxisSize.min,
      children: [
        Row(
          children: [
            Expanded(child: getConnectionPageTitle(context, isWeb)),
            const SizedBox(width: 4),
            _buildAccountAction(),
          ],
        ),
        const SizedBox(height: 8),
        BeaconConnectBar(
            field: field, label: translate('Connect'), onConnect: onConnect),
      ],
    );
    Widget buildQuickAction({
      required IconData icon,
      required String label,
      required VoidCallback onPressed,
    }) {
      return TextButton.icon(
        style: TextButton.styleFrom(
          padding: const EdgeInsets.symmetric(horizontal: 4, vertical: 4),
          minimumSize: Size.zero,
          tapTargetSize: MaterialTapTargetSize.shrinkWrap,
        ),
        icon: Icon(icon, size: 15),
        onPressed: onPressed,
        label: Text(label, style: const TextStyle(fontSize: 12.5)),
      );
    }

    final quickActions = LayoutBuilder(
      builder: (context, constraints) {
        return SingleChildScrollView(
          scrollDirection: Axis.horizontal,
          child: ConstrainedBox(
            constraints: BoxConstraints(minWidth: constraints.maxWidth),
            child: Row(
              mainAxisAlignment: MainAxisAlignment.spaceBetween,
              children: [
                buildQuickAction(
                  icon: Icons.folder_outlined,
                  label: translate('Files'),
                  onPressed: () =>
                      connect(context, _idController.id, isFileTransfer: true),
                ),
                buildQuickAction(
                  icon: Icons.terminal,
                  label: translate('Terminal'),
                  onPressed: () =>
                      connect(context, _idController.id, isTerminal: true),
                ),
                buildQuickAction(
                  icon: Icons.videocam_outlined,
                  label: translate('Camera'),
                  onPressed: () =>
                      connect(context, _idController.id, isViewCamera: true),
                ),
                buildQuickAction(
                  icon: Icons.visibility_outlined,
                  label: translate('View'),
                  onPressed: () =>
                      connect(context, _idController.id, viewOnly: true),
                ),
                buildQuickAction(
                  icon: Icons.visibility_off_outlined,
                  label: translate('Privacy'),
                  onPressed: () =>
                      connect(context, _idController.id, privacyMode: true),
                ),
              ],
            ),
          ),
        );
      },
    );
    final child = Padding(
      padding: const EdgeInsets.only(top: 2, bottom: 4),
      child: Column(
        mainAxisSize: MainAxisSize.min,
        children: [
          Stack(
            children: [
              Row(
                children: [
                  if (showSideCoast) const SizedBox(width: 96),
                  Expanded(child: rightColumn),
                ],
              ),
              if (showSideCoast)
                const Positioned(
                  left: 0,
                  top: 0,
                  bottom: 0,
                  width: 88,
                  child: ClipRect(child: BeaconCoast(fit: BoxFit.cover)),
                ),
            ],
          ),
          const SizedBox(height: 4),
          quickActions,
        ],
      ),
    );
    return Align(
        alignment: Alignment.topCenter,
        child: Container(
            constraints: isWebDesktop ? null : kMobilePageConstraints,
            child: child));
  }

  Widget _buildAccountAction() {
    if (bind.isDisableAccount()) return const SizedBox.shrink();
    return Obx(() {
      final loggedIn = gFFI.userModel.userName.value.isNotEmpty;
      final label = loggedIn
          ? gFFI.userModel.accountLabelWithHandle
          : translate('Login');
      return InkWell(
        borderRadius: BorderRadius.circular(6),
        onTap: () {
          if (loggedIn) {
            logOutConfirmDialog();
          } else {
            loginDialog();
          }
        },
        child: Padding(
          padding: const EdgeInsets.symmetric(horizontal: 4, vertical: 2),
          child: Row(
            mainAxisSize: MainAxisSize.min,
            children: [
              Icon(
                loggedIn ? Icons.person : Icons.person_outline,
                size: 16,
                color: beaconBlue,
              ),
              const SizedBox(width: 3),
              ConstrainedBox(
                constraints: const BoxConstraints(maxWidth: 72),
                child: Text(
                  label,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: const TextStyle(
                    fontSize: 13,
                    fontWeight: FontWeight.w500,
                    color: beaconBlue,
                  ),
                ),
              ),
            ],
          ),
        ),
      );
    });
  }

  @override
  void dispose() {
    _uniLinksSubscription?.cancel();
    _idController.dispose();
    _idFocusNode.removeListener(onFocusChanged);
    _allPeersLoader.clear();
    _idFocusNode.dispose();
    _idEditingController.dispose();
    if (Get.isRegistered<IDTextEditingController>()) {
      Get.delete<IDTextEditingController>();
    }
    if (Get.isRegistered<TextEditingController>()) {
      Get.delete<TextEditingController>();
    }
    super.dispose();
  }
}
