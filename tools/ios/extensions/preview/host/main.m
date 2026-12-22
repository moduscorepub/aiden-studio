// The preview's host app: a UIKit shell with no Swift in it, linked by clang
// against libAidenActivityBridge.a the way Aiden's Rust executable is, so the
// bridge's C surface is exercised as Aiden will call it.
//
// It is driven without touching the screen. Each command is a Darwin
// notification,
//   xcrun simctl spawn <udid> notifyutil -p <bundle id>.cmd.<name>
// whose arguments, if any, are a JSON file the sender put in the app's
// Documents first:
//   show   command.json {"grant","state":{content state},"stale_s",
//          "forget_key"} -> aiden_activity_start_or_update, the keys of
//          keys.json stored first. The bridge shows only a state whose text
//          it can open; with `forget_key` the keys are deleted as soon as it
//          took the state, before the extension draws it, which is how a
//          view without the grant's key is seen
//   end    command.json {"grant","state"?,"dismiss_s"} -> aiden_activity_end
//   keys   keys.json, written as it is to the keychain item the bridge and
//          the extensions read their push keys from (shared/KeyStore.swift)
//   home   leaves the foreground, as the home gesture does
//   leave  leaves the foreground and, once in the background, shows
//          command.json's state again with an alert, which is what expands
//          the Dynamic Island
// Every command, push token and answer appends a line to Documents/preview.log.
// Commands are sent to the app in the foreground only: in the background its
// process is throttled, and on a busy Mac it hears them tens of seconds late.
#import <UIKit/UIKit.h>
#include <notify.h>

extern bool aiden_activity_supported(void);
extern int32_t aiden_activity_start_or_update(const char *grant, const char *state_json, bool alert, uint32_t stale_s);
extern void aiden_activity_end(const char *grant, const char *state_json, uint32_t dismiss_s);
extern void aiden_activity_set_token_handler(void (*handler)(const char *grant, const char *token));
extern void aiden_activity_set_answer_handler(void (*handler)(const char *grant, const char *ask, const char *answer));

static UILabel *label;
static BOOL alert_in_background;

static NSString *document(NSString *name) {
	NSString *directory = NSSearchPathForDirectoriesInDomains(NSDocumentDirectory, NSUserDomainMask, YES).firstObject;
	return [directory stringByAppendingPathComponent:name];
}

static void say(NSString *line) {
	NSLog(@"preview: %@", line);
	NSData *data = [[line stringByAppendingString:@"\n"] dataUsingEncoding:NSUTF8StringEncoding];
	NSFileHandle *handle = [NSFileHandle fileHandleForWritingAtPath:document(@"preview.log")];
	if (handle) {
		[handle seekToEndOfFile];
		[handle writeData:data];
		[handle closeFile];
	} else {
		[data writeToFile:document(@"preview.log") atomically:YES];
	}
	label.text = [NSString stringWithFormat:@"%@\n%@", label.text ?: @"", line];
}

static void on_token(const char *grant, const char *token) {
	say([NSString stringWithFormat:@"token grant=%s token=%s", grant ?: "(start)", token ?: "(gone)"]);
}

static void on_answer(const char *grant, const char *ask, const char *answer) {
	say([NSString stringWithFormat:@"answer grant=%s ask=%s answer=%s state=%ld", grant, ask, answer,
		(long)UIApplication.sharedApplication.applicationState]);
}

static NSDictionary *command(void) {
	NSData *data = [NSData dataWithContentsOfFile:document(@"command.json")];
	return data ? [NSJSONSerialization JSONObjectWithData:data options:0 error:nil] : nil;
}

static const char *state_json(NSDictionary *command) {
	NSDictionary *state = command[@"state"];
	if (![state isKindOfClass:NSDictionary.class]) return NULL;
	NSData *data = [NSJSONSerialization dataWithJSONObject:state options:0 error:nil];
	return [[NSString alloc] initWithData:data encoding:NSUTF8StringEncoding].UTF8String;
}

// The item of shared/KeyStore.swift: generic password, access group
// `group.<bundle id>`, service `<bundle id>.push-keys`, account `keys`.
static NSDictionary *keys_item(void) {
	NSString *bundle = NSBundle.mainBundle.bundleIdentifier;
	return @{
		(id)kSecClass: (id)kSecClassGenericPassword,
		(id)kSecAttrService: [bundle stringByAppendingString:@".push-keys"],
		(id)kSecAttrAccount: @"keys",
		(id)kSecAttrAccessGroup: [@"group." stringByAppendingString:bundle],
		(id)kSecAttrSynchronizable: @NO,
	};
}

static OSStatus write_keys(NSData *value) {
	SecItemDelete((CFDictionaryRef)keys_item());
	NSMutableDictionary *add = [keys_item() mutableCopy];
	add[(id)kSecValueData] = value;
	add[(id)kSecAttrAccessible] = (id)kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly;
	return SecItemAdd((CFDictionaryRef)add, NULL);
}

static int32_t show(BOOL alert) {
	NSDictionary *args = command();
	NSData *keys = [NSData dataWithContentsOfFile:document(@"keys.json")];
	if (keys) write_keys(keys);
	int32_t result = aiden_activity_start_or_update([args[@"grant"] UTF8String] ?: "", state_json(args) ?: "", alert,
		[args[@"stale_s"] unsignedIntValue]);
	if ([args[@"forget_key"] boolValue]) SecItemDelete((CFDictionaryRef)keys_item());
	return result;
}

static void run(NSString *name) {
	if ([name isEqual:@"show"]) {
		say([NSString stringWithFormat:@"show -> %d", show(NO)]);
	} else if ([name isEqual:@"end"]) {
		NSDictionary *args = command();
		aiden_activity_end([args[@"grant"] UTF8String] ?: "", state_json(args), [args[@"dismiss_s"] unsignedIntValue]);
		say(@"end");
	} else if ([name isEqual:@"keys"]) {
		NSData *keys = [NSData dataWithContentsOfFile:document(@"keys.json")];
		say([NSString stringWithFormat:@"keys -> %d", keys ? (int)write_keys(keys) : -1]);
	} else if ([name isEqual:@"home"] || [name isEqual:@"leave"]) {
		alert_in_background = [name isEqual:@"leave"];
		[UIApplication.sharedApplication performSelector:NSSelectorFromString(@"suspend")];
		if (!alert_in_background) say(@"home");
	}
}

@interface SceneDelegate : UIResponder <UIWindowSceneDelegate>
@property(nonatomic, strong) UIWindow *window;
@end

@implementation SceneDelegate
- (void)scene:(UIScene *)scene willConnectToSession:(UISceneSession *)session options:(UISceneConnectionOptions *)options {
	self.window = [[UIWindow alloc] initWithWindowScene:(UIWindowScene *)scene];
	UIViewController *controller = [UIViewController new];
	controller.view.backgroundColor = UIColor.systemBackgroundColor;
	label = [[UILabel alloc] initWithFrame:CGRectInset(controller.view.bounds, 16, 80)];
	label.autoresizingMask = UIViewAutoresizingFlexibleWidth | UIViewAutoresizingFlexibleHeight;
	label.numberOfLines = 0;
	label.font = [UIFont monospacedSystemFontOfSize:12 weight:UIFontWeightRegular];
	[controller.view addSubview:label];
	self.window.rootViewController = controller;
	[self.window makeKeyAndVisible];
}

- (void)sceneDidEnterBackground:(UIScene *)scene {
	// Time for the update below, and for the tokens that follow a start, to
	// go through.
	UIApplication *app = UIApplication.sharedApplication;
	__block UIBackgroundTaskIdentifier task = [app beginBackgroundTaskWithName:@"preview" expirationHandler:^{
		[app endBackgroundTask:task];
		task = UIBackgroundTaskInvalid;
	}];
	if (alert_in_background) {
		alert_in_background = NO;
		say([NSString stringWithFormat:@"leave -> %d", show(YES)]);
	}
}
@end

@interface AppDelegate : UIResponder <UIApplicationDelegate>
@end

@implementation AppDelegate
- (BOOL)application:(UIApplication *)application didFinishLaunchingWithOptions:(NSDictionary *)options {
	aiden_activity_set_answer_handler(on_answer);
	aiden_activity_set_token_handler(on_token);
	say([NSString stringWithFormat:@"launched supported=%d", aiden_activity_supported()]);
	NSString *prefix = [NSBundle.mainBundle.bundleIdentifier stringByAppendingString:@".cmd."];
	for (NSString *name in @[@"show", @"end", @"keys", @"home", @"leave"]) {
		int token;
		notify_register_dispatch([prefix stringByAppendingString:name].UTF8String, &token, dispatch_get_main_queue(), ^(int t) {
			run(name);
		});
	}
	return YES;
}

- (UISceneConfiguration *)application:(UIApplication *)application
	configurationForConnectingSceneSession:(UISceneSession *)session
	options:(UISceneConnectionOptions *)options {
	UISceneConfiguration *configuration = [[UISceneConfiguration alloc] initWithName:@"Default" sessionRole:session.role];
	configuration.delegateClass = SceneDelegate.class;
	return configuration;
}
@end

int main(int argc, char **argv) {
	@autoreleasepool {
		return UIApplicationMain(argc, argv, nil, NSStringFromClass(AppDelegate.class));
	}
}
